//! Minimal, zero-dependency ELF64 `.modinfo` vermagic patcher for GKI LKM loading.
//!
//! Matches `tiann/KernelSU` (`ksuinit`): on stock GKI kernels where `CONFIG_MODULE_FORCE_LOAD`
//! is disabled, a `.ko` built against the same KMI (`android15-6.6`, etc.) can still be rejected
//! with `ENOEXEC` if the exact patch-level `vermagic` string differs. Reading the required
//! vermagic from `/dev/kmsg`, replacing `vermagic=...` inside `.modinfo` in memory, and retrying
//! `SYS_init_module` resolves the mismatch cleanly while preserving KMI symbol CRC verification.

use anyhow::{Context, Result, bail, ensure};

const EI_CLASS: usize = 4;
const EI_DATA: usize = 5;
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ELFDATA2MSB: u8 = 2;
const ELF64_EHDR_SIZE: usize = 64;
const ELF64_SHDR_SIZE: usize = 64;

fn read_u16(buf: &[u8], off: usize, le: bool) -> Result<u16> {
    let bytes: [u8; 2] = buf
        .get(off..off + 2)
        .context("ELF u16 out of bounds")?
        .try_into()?;
    Ok(if le {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    })
}

fn read_u32(buf: &[u8], off: usize, le: bool) -> Result<u32> {
    let bytes: [u8; 4] = buf
        .get(off..off + 4)
        .context("ELF u32 out of bounds")?
        .try_into()?;
    Ok(if le {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
}

fn read_u64(buf: &[u8], off: usize, le: bool) -> Result<u64> {
    let bytes: [u8; 8] = buf
        .get(off..off + 8)
        .context("ELF u64 out of bounds")?
        .try_into()?;
    Ok(if le {
        u64::from_le_bytes(bytes)
    } else {
        u64::from_be_bytes(bytes)
    })
}

fn write_u64(buf: &mut [u8], off: usize, val: u64, le: bool) -> Result<()> {
    let dst = buf
        .get_mut(off..off + 8)
        .context("ELF write out of bounds")?;
    let bytes = if le {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    };
    dst.copy_from_slice(&bytes);
    Ok(())
}

fn align_up(value: usize, align: usize) -> Result<usize> {
    let align = align.max(1);
    ensure!(align.is_power_of_two(), "invalid ELF section alignment");
    let rem = value % align;
    if rem == 0 {
        Ok(value)
    } else {
        value
            .checked_add(align - rem)
            .context("ELF alignment overflow")
    }
}

/// Parse `version magic '...' should be '<required>'` from `/dev/kmsg` output.
pub fn extract_required_vermagic(kmsg: &str) -> Option<String> {
    const PREFIX: &str = "version magic '";
    const SEP: &str = "' should be '";

    for record in kmsg.lines().rev() {
        let msg = record.split_once(';').map(|(_, m)| m).unwrap_or(record);
        let Some(pos) = msg.find(PREFIX) else {
            continue;
        };
        let after = &msg[pos + PREFIX.len()..];
        let Some(sep_pos) = after.find(SEP) else {
            continue;
        };
        let rest = &after[sep_pos + SEP.len()..];
        let Some(end_quote) = rest.find('\'') else {
            continue;
        };
        let required = &rest[..end_quote];
        if !required.is_empty() {
            return Some(required.to_owned());
        }
    }
    None
}

/// Replace the `vermagic=` entry inside an ELF64 `.ko` image's `.modinfo` section in memory.
pub fn replace_module_vermagic(buffer: &mut Vec<u8>, required_vermagic: &str) -> Result<()> {
    ensure!(buffer.len() >= ELF64_EHDR_SIZE, "ELF buffer too small");
    ensure!(&buffer[0..4] == b"\x7fELF", "not an ELF file");
    ensure!(
        buffer[EI_CLASS] == ELFCLASS64,
        "only ELF64 modules are supported"
    );
    let le = match buffer[EI_DATA] {
        ELFDATA2LSB => true,
        ELFDATA2MSB => false,
        _ => bail!("unknown ELF endianness"),
    };

    let e_shoff = usize::try_from(read_u64(buffer, 0x28, le)?).context("e_shoff overflow")?;
    let e_shentsize = usize::from(read_u16(buffer, 0x3A, le)?);
    let e_shnum = usize::from(read_u16(buffer, 0x3C, le)?);
    let e_shstrndx = usize::from(read_u16(buffer, 0x3E, le)?);

    ensure!(e_shentsize >= ELF64_SHDR_SIZE, "invalid e_shentsize");
    ensure!(e_shstrndx < e_shnum, "invalid e_shstrndx");

    let shstr_hdr = e_shoff
        .checked_add(
            e_shstrndx
                .checked_mul(e_shentsize)
                .context("shstr overflow")?,
        )
        .context("shstr header overflow")?;
    let shstr_off = usize::try_from(read_u64(buffer, shstr_hdr + 0x18, le)?)?;
    let shstr_size = usize::try_from(read_u64(buffer, shstr_hdr + 0x20, le)?)?;
    let shstr_end = shstr_off
        .checked_add(shstr_size)
        .context("shstr end overflow")?;
    ensure!(shstr_end <= buffer.len(), "shstrtab out of bounds");

    let mut modinfo = None;
    for idx in 0..e_shnum {
        let hdr_off = e_shoff
            .checked_add(idx.checked_mul(e_shentsize).context("shdr mul overflow")?)
            .context("shdr offset overflow")?;
        let sh_name = usize::try_from(read_u32(buffer, hdr_off, le)?)?;
        if sh_name >= shstr_size {
            continue;
        }
        let name_slice = &buffer[shstr_off + sh_name..shstr_end];
        let name_len = name_slice
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_slice.len());
        if &name_slice[..name_len] != b".modinfo" {
            continue;
        }

        let offset = usize::try_from(read_u64(buffer, hdr_off + 0x18, le)?)?;
        let size = usize::try_from(read_u64(buffer, hdr_off + 0x20, le)?)?;
        let align = usize::try_from(read_u64(buffer, hdr_off + 0x30, le)?).unwrap_or(1);
        ensure!(
            offset.checked_add(size).is_some_and(|e| e <= buffer.len()),
            ".modinfo out of bounds"
        );
        modinfo = Some((hdr_off, offset, size, align));
        break;
    }

    let (hdr_off, offset, size, align) = modinfo.context("module has no .modinfo section")?;
    let replacement = format!("vermagic={required_vermagic}");
    let mut new_modinfo = Vec::with_capacity(size.max(replacement.len() + 1));
    let mut replaced = false;

    for entry in buffer[offset..offset + size].split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with(b"vermagic=") {
            if !replaced {
                new_modinfo.extend_from_slice(replacement.as_bytes());
                new_modinfo.push(0);
                replaced = true;
            }
        } else {
            new_modinfo.extend_from_slice(entry);
            new_modinfo.push(0);
        }
    }
    if !replaced {
        new_modinfo.extend_from_slice(replacement.as_bytes());
        new_modinfo.push(0);
    }

    let new_offset = align_up(buffer.len(), align)?;
    buffer.resize(new_offset, 0);
    buffer.extend_from_slice(&new_modinfo);

    // Update Elf64_Shdr.sh_offset (+0x18) and sh_size (+0x20).
    write_u64(buffer, hdr_off + 0x18, new_offset as u64, le)?;
    write_u64(buffer, hdr_off + 0x20, new_modinfo.len() as u64, le)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_vermagic_from_kmsg() {
        let log = "4,123,456,-;ksu_mgr_switch: version magic '6.6.50-android15-8 SMP preempt mod_unload modversions aarch64' should be '6.6.82-android15-8-g12345 SMP preempt mod_unload modversions aarch64'\n";
        assert_eq!(
            extract_required_vermagic(log).as_deref(),
            Some("6.6.82-android15-8-g12345 SMP preempt mod_unload modversions aarch64")
        );
        assert_eq!(extract_required_vermagic("unrelated kernel log"), None);
    }

    #[test]
    fn patches_vermagic_in_minimal_elf64() {
        // Build a minimal valid ELF64 with 3 sections: NULL, .shstrtab, .modinfo
        let shstrtab = b"\0.shstrtab\0.modinfo\0";
        let modinfo = b"license=GPL\0vermagic=6.6.50-android15-8 SMP\0name=ksu_mgr_switch\0";

        let shstr_off = 64usize;
        let modinfo_off = shstr_off + shstrtab.len();
        let shoff = align_up(modinfo_off + modinfo.len(), 8).unwrap();

        let mut buf = vec![0u8; shoff + 3 * ELF64_SHDR_SIZE];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[EI_CLASS] = ELFCLASS64;
        buf[EI_DATA] = ELFDATA2LSB;
        buf[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
        buf[0x3A..0x3C].copy_from_slice(&(ELF64_SHDR_SIZE as u16).to_le_bytes());
        buf[0x3C..0x3E].copy_from_slice(&3u16.to_le_bytes());
        buf[0x3E..0x40].copy_from_slice(&1u16.to_le_bytes());

        buf[shstr_off..shstr_off + shstrtab.len()].copy_from_slice(shstrtab);
        buf[modinfo_off..modinfo_off + modinfo.len()].copy_from_slice(modinfo);

        // Section 1: .shstrtab (sh_name = 1)
        let s1 = shoff + ELF64_SHDR_SIZE;
        buf[s1..s1 + 4].copy_from_slice(&1u32.to_le_bytes());
        buf[s1 + 0x18..s1 + 0x20].copy_from_slice(&(shstr_off as u64).to_le_bytes());
        buf[s1 + 0x20..s1 + 0x28].copy_from_slice(&(shstrtab.len() as u64).to_le_bytes());

        // Section 2: .modinfo (sh_name = 11)
        let s2 = shoff + 2 * ELF64_SHDR_SIZE;
        buf[s2..s2 + 4].copy_from_slice(&11u32.to_le_bytes());
        buf[s2 + 0x18..s2 + 0x20].copy_from_slice(&(modinfo_off as u64).to_le_bytes());
        buf[s2 + 0x20..s2 + 0x28].copy_from_slice(&(modinfo.len() as u64).to_le_bytes());
        buf[s2 + 0x30..s2 + 0x38].copy_from_slice(&1u64.to_le_bytes());

        let wanted = "6.6.82-android15-8-gdeadbeef SMP preempt mod_unload modversions aarch64";
        replace_module_vermagic(&mut buf, wanted).unwrap();

        let new_off = read_u64(&buf, s2 + 0x18, true).unwrap() as usize;
        let new_sz = read_u64(&buf, s2 + 0x20, true).unwrap() as usize;
        let entries: Vec<&[u8]> = buf[new_off..new_off + new_sz]
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .collect();
        assert!(entries.contains(&b"license=GPL".as_slice()));
        assert!(entries.contains(&b"name=ksu_mgr_switch".as_slice()));
        assert!(entries.contains(&format!("vermagic={wanted}").as_bytes()));
    }
}
