// SPDX-License-Identifier: GPL-2.0-only OR MIT
/*
 * KsuSwitch companion LKM (ksu_mgr_switch.ko)
 *
 * Dual-mode KernelSU manager switcher supporting:
 *   - multi_sig   : ksu_register_manager / ksu_unregister_manager_by_signature_index (slot 252)
 *   - single_appid: ksu_set_manager_appid + track_throne(false) re-crowning on restore
 *
 * Includes kretprobe + workqueue rescan protection and KCFI-safe indirect calls.
 */

#define pr_fmt(fmt) "ksu_mgr_switch: " fmt

#include <linux/atomic.h>
#include <linux/compiler.h>
#include <linux/errno.h>
#include <linux/init.h>
#include <linux/kernel.h>
#include <linux/kprobes.h>
#include <linux/module.h>
#include <linux/moduleparam.h>
#include <linux/mutex.h>
#include <linux/string.h>
#include <linux/types.h>
#include <linux/workqueue.h>

#ifndef __nocfi
#if defined(__clang__) && defined(__has_attribute)
#if __has_attribute(no_sanitize)
#define __nocfi __attribute__((no_sanitize("cfi")))
#else
#define __nocfi
#endif
#else
#define __nocfi
#endif
#endif

#define KSU_PER_USER_RANGE          100000U
#define KSU_FIRST_APP_UID           10000U
#define KSU_LAST_APP_UID            19999U
#define KSU_INVALID_APPID           ((uid_t)-1)
/*
 * Sentinel appid used right before track_throne(false):
 * Upstream KernelSU's track_throne() skips search_manager() if ksu_manager_appid
 * is already KSU_INVALID_APPID because cached_manager_apk_path stays non-empty.
 * Setting a valid non-matching sentinel (neither -1, 0, nor an app UID) hits the
 * `np->uid != ksu_get_manager_appid()` branch, which clears cached_manager_apk_path
 * and cleanly re-crowns the stock manager.
 */
#define KSU_RECROWN_SENTINEL_APPID  ((uid_t)0xFFFFFFFEU)
#define KSU_SWITCH_SIG_INDEX        252U

enum ksu_switch_mode {
	MODE_NONE = 0,
	MODE_MULTI_SIG,
	MODE_SINGLE_APPID,
};

typedef unsigned long (*kallsyms_lookup_name_t)(const char *name);
typedef void (*ksu_register_manager_t)(u32 uid, u8 signature_index);
typedef void (*ksu_unregister_manager_by_sig_t)(u8 signature_index);
typedef void (*ksu_set_manager_appid_t)(uid_t appid);
typedef void (*ksu_mark_running_process_t)(void);
typedef void (*track_throne_t)(bool prune_only);

/* Optional userspace-injected kallsyms_lookup_name address (not exposed in sysfs). */
static unsigned long kallsyms_lookup_name_fn;
module_param(kallsyms_lookup_name_fn, ulong, 0000);
MODULE_PARM_DESC(kallsyms_lookup_name_fn,
		 "Address of kallsyms_lookup_name resolved by userspace (0 = kprobe bootstrap)");

static kallsyms_lookup_name_t fn_kallsyms_lookup_name;
static ksu_register_manager_t fn_register_manager;
static ksu_unregister_manager_by_sig_t fn_unregister_manager_by_sig;
static ksu_set_manager_appid_t fn_set_manager_appid;
static ksu_mark_running_process_t fn_mark_running_process;
static track_throne_t fn_track_throne;

static enum ksu_switch_mode g_mode = MODE_NONE;
static DEFINE_MUTEX(g_lock);
static u32 g_target_uid;
static bool g_lock_on_rescan = true;
static atomic_t g_restore_count = ATOMIC_INIT(0);
static atomic_t g_exiting = ATOMIC_INIT(0);

static struct work_struct g_restore_work;
#ifdef CONFIG_KPROBES
static struct kretprobe g_rp;
#endif
static bool g_rp_registered;

static inline bool is_ordinary_app_uid(u32 uid)
{
	u32 appid = uid % KSU_PER_USER_RANGE;

	return appid >= KSU_FIRST_APP_UID && appid <= KSU_LAST_APP_UID;
}

static inline const char *mode_name(enum ksu_switch_mode mode)
{
	switch (mode) {
	case MODE_MULTI_SIG:
		return "multi_sig";
	case MODE_SINGLE_APPID:
		return "single_appid";
	default:
		return "none";
	}
}

/*
 * Keep every indirect call to an unexported symbol inside a non-inlined __nocfi
 * helper so Clang KCFI/CFI does not instrument the callsite if inlined.
 */
static noinline __nocfi unsigned long call_kallsyms_lookup_name(const char *name)
{
	if (!fn_kallsyms_lookup_name)
		return 0;
	return fn_kallsyms_lookup_name(name);
}

static noinline __nocfi void call_register_manager(u32 uid, u8 sig_index)
{
	if (fn_register_manager)
		fn_register_manager(uid, sig_index);
}

static noinline __nocfi void call_unregister_manager_by_sig(u8 sig_index)
{
	if (fn_unregister_manager_by_sig)
		fn_unregister_manager_by_sig(sig_index);
}

static noinline __nocfi void call_set_manager_appid(uid_t appid)
{
	if (fn_set_manager_appid)
		fn_set_manager_appid(appid);
}

static noinline __nocfi void call_mark_running_process(void)
{
	if (fn_mark_running_process)
		fn_mark_running_process();
}

static noinline __nocfi void call_track_throne(bool prune_only)
{
	if (fn_track_throne)
		fn_track_throne(prune_only);
}

static void apply_target_locked(u32 uid)
{
	if (g_mode == MODE_MULTI_SIG) {
		call_unregister_manager_by_sig(KSU_SWITCH_SIG_INDEX);
		call_register_manager(uid, KSU_SWITCH_SIG_INDEX);
	} else if (g_mode == MODE_SINGLE_APPID) {
		call_set_manager_appid((uid_t)(uid % KSU_PER_USER_RANGE));
	}
}

static bool clear_target_locked(void)
{
	bool need_recrown = false;

	if (g_mode == MODE_MULTI_SIG) {
		call_unregister_manager_by_sig(KSU_SWITCH_SIG_INDEX);
	} else if (g_mode == MODE_SINGLE_APPID) {
		if (fn_track_throne) {
			call_set_manager_appid(KSU_RECROWN_SENTINEL_APPID);
			need_recrown = true;
		} else {
			call_set_manager_appid(KSU_INVALID_APPID);
		}
	}
	WRITE_ONCE(g_target_uid, 0);
	return need_recrown;
}

static void restore_work_fn(struct work_struct *work)
{
	u32 applied_uid = 0;

	(void)work;

	if (atomic_read(&g_exiting) || !READ_ONCE(g_lock_on_rescan))
		return;

	mutex_lock(&g_lock);
	if (!atomic_read(&g_exiting) && READ_ONCE(g_lock_on_rescan)) {
		u32 target = READ_ONCE(g_target_uid);

		if (target != 0) {
			apply_target_locked(target);
			atomic_inc(&g_restore_count);
			applied_uid = target;
		}
	}
	mutex_unlock(&g_lock);

	if (applied_uid != 0) {
		call_mark_running_process();
		pr_info("re-applied manager uid=%u after throne rescan\n", applied_uid);
	}
}

#ifdef CONFIG_KPROBES
static int throne_ret_handler(struct kretprobe_instance *ri, struct pt_regs *regs)
{
	(void)ri;
	(void)regs;

	if (atomic_read(&g_exiting))
		return 0;

	if (READ_ONCE(g_lock_on_rescan) && READ_ONCE(g_target_uid) != 0)
		schedule_work(&g_restore_work);

	return 0;
}
#endif

static int param_uid_set(const char *val, const struct kernel_param *kp)
{
	u32 new_uid = 0;
	bool need_recrown = false;
	bool changed = false;
	int ret;

	(void)kp;

	if (atomic_read(&g_exiting))
		return -ENODEV;

	ret = kstrtou32(val, 0, &new_uid);
	if (ret)
		return ret;

	if (new_uid != 0 && !is_ordinary_app_uid(new_uid))
		return -EINVAL;

	mutex_lock(&g_lock);
	if (atomic_read(&g_exiting)) {
		mutex_unlock(&g_lock);
		return -ENODEV;
	}

	if (new_uid == 0) {
		need_recrown = clear_target_locked();
		changed = true;
	} else {
		WRITE_ONCE(g_target_uid, new_uid);
		apply_target_locked(new_uid);
		changed = true;
	}
	mutex_unlock(&g_lock);

	/* Invoke track_throne & mark_running_process outside g_lock to prevent deadlocks. */
	if (need_recrown && fn_track_throne)
		call_track_throne(false);
	if (changed)
		call_mark_running_process();

	if (new_uid == 0)
		pr_info("cleared override (mode=%s, recrown=%d)\n",
			mode_name(g_mode), need_recrown ? 1 : 0);
	else
		pr_info("switched manager to uid=%u appid=%u (mode=%s)\n",
			new_uid, new_uid % KSU_PER_USER_RANGE, mode_name(g_mode));

	return 0;
}

static int param_uid_get(char *buffer, const struct kernel_param *kp)
{
	(void)kp;
	return scnprintf(buffer, PAGE_SIZE, "%u\n", READ_ONCE(g_target_uid));
}

static const struct kernel_param_ops uid_param_ops = {
	.set = param_uid_set,
	.get = param_uid_get,
};
module_param_cb(uid, &uid_param_ops, NULL, 0600);
MODULE_PARM_DESC(uid, "Target manager full UID (0 restores default)");

static int param_status_get(char *buffer, const struct kernel_param *kp)
{
	(void)kp;
	return scnprintf(buffer, PAGE_SIZE,
			 "uid=%u mode=%s reg=%d unreg=%d set_appid=%d rp=%d mark=%d track=%d\n",
			 READ_ONCE(g_target_uid),
			 mode_name(g_mode),
			 fn_register_manager ? 1 : 0,
			 fn_unregister_manager_by_sig ? 1 : 0,
			 fn_set_manager_appid ? 1 : 0,
			 g_rp_registered ? 1 : 0,
			 fn_mark_running_process ? 1 : 0,
			 fn_track_throne ? 1 : 0);
}

static const struct kernel_param_ops status_param_ops = {
	.get = param_status_get,
};
module_param_cb(status, &status_param_ops, NULL, 0400);
MODULE_PARM_DESC(status, "Read-only diagnostic status");

static int param_restore_count_get(char *buffer, const struct kernel_param *kp)
{
	(void)kp;
	return scnprintf(buffer, PAGE_SIZE, "%d\n", atomic_read(&g_restore_count));
}

static const struct kernel_param_ops restore_count_param_ops = {
	.get = param_restore_count_get,
};
module_param_cb(restore_count, &restore_count_param_ops, NULL, 0400);
MODULE_PARM_DESC(restore_count, "Number of rescan re-apply operations");

static int param_lock_on_rescan_set(const char *val, const struct kernel_param *kp)
{
	bool enabled = true;
	int ret;

	(void)kp;
	ret = kstrtobool(val, &enabled);
	if (ret)
		return ret;
	WRITE_ONCE(g_lock_on_rescan, enabled);
	return 0;
}

static int param_lock_on_rescan_get(char *buffer, const struct kernel_param *kp)
{
	(void)kp;
	return scnprintf(buffer, PAGE_SIZE, "%d\n", READ_ONCE(g_lock_on_rescan) ? 1 : 0);
}

static const struct kernel_param_ops lock_on_rescan_param_ops = {
	.set = param_lock_on_rescan_set,
	.get = param_lock_on_rescan_get,
};
module_param_cb(lock_on_rescan, &lock_on_rescan_param_ops, NULL, 0600);
MODULE_PARM_DESC(lock_on_rescan, "Re-apply target UID after throne_tracker rescan (default 1)");

static int resolve_kallsyms_lookup(void)
{
	if (kallsyms_lookup_name_fn) {
		fn_kallsyms_lookup_name = (kallsyms_lookup_name_t)kallsyms_lookup_name_fn;
		return 0;
	}

#ifdef CONFIG_KPROBES
	/* Fallback: bootstrap kallsyms_lookup_name via a temporary kprobe. */
	{
		struct kprobe kp = {
			.symbol_name = "kallsyms_lookup_name",
		};
		int ret = register_kprobe(&kp);

		if (ret < 0) {
			pr_err("kprobe bootstrap for kallsyms_lookup_name failed: %d\n", ret);
			return ret;
		}
		fn_kallsyms_lookup_name = (kallsyms_lookup_name_t)(unsigned long)kp.addr;
		unregister_kprobe(&kp);
	}
#endif

	if (!fn_kallsyms_lookup_name)
		return -ENOENT;
	return 0;
}

static int register_rescan_probe(const char *primary, const char *fallback)
{
#ifdef CONFIG_KPROBES
	int ret;

	memset(&g_rp, 0, sizeof(g_rp));
	g_rp.handler = throne_ret_handler;
	g_rp.maxactive = 16;

	if (primary) {
		g_rp.kp.symbol_name = primary;
		ret = register_kretprobe(&g_rp);
		if (ret == 0) {
			g_rp_registered = true;
			pr_info("registered kretprobe on %s\n", primary);
			return 0;
		}
		pr_warn("kretprobe on %s failed (%d)\n", primary, ret);
	}

	if (fallback) {
		memset(&g_rp, 0, sizeof(g_rp));
		g_rp.handler = throne_ret_handler;
		g_rp.maxactive = 16;
		g_rp.kp.symbol_name = fallback;
		ret = register_kretprobe(&g_rp);
		if (ret == 0) {
			g_rp_registered = true;
			pr_info("registered kretprobe on %s\n", fallback);
			return 0;
		}
		pr_warn("kretprobe on %s failed (%d)\n", fallback, ret);
	}
#else
	(void)primary;
	(void)fallback;
#endif
	return -ENOENT;
}

static int __init ksu_mgr_switch_init(void)
{
	unsigned long addr;
	int ret;

	INIT_WORK(&g_restore_work, restore_work_fn);
	atomic_set(&g_exiting, 0);

	ret = resolve_kallsyms_lookup();
	if (ret) {
		pr_err("unable to resolve kallsyms_lookup_name (%d)\n", ret);
		return ret;
	}

	addr = call_kallsyms_lookup_name("ksu_register_manager");
	fn_register_manager = (ksu_register_manager_t)addr;

	addr = call_kallsyms_lookup_name("ksu_unregister_manager_by_signature_index");
	fn_unregister_manager_by_sig = (ksu_unregister_manager_by_sig_t)addr;

	addr = call_kallsyms_lookup_name("ksu_set_manager_appid");
	if (!addr)
		addr = call_kallsyms_lookup_name("ksu_set_manager_uid");
	fn_set_manager_appid = (ksu_set_manager_appid_t)addr;

	addr = call_kallsyms_lookup_name("ksu_mark_running_process");
	fn_mark_running_process = (ksu_mark_running_process_t)addr;

	addr = call_kallsyms_lookup_name("track_throne");
	fn_track_throne = (track_throne_t)addr;

	if (fn_register_manager && fn_unregister_manager_by_sig) {
		g_mode = MODE_MULTI_SIG;
		register_rescan_probe("do_track_throne", "track_throne");
	} else if (fn_set_manager_appid) {
		g_mode = MODE_SINGLE_APPID;
		register_rescan_probe("track_throne", "do_track_throne");
	} else {
		pr_err("no compatible KernelSU manager symbols found (inlined or not loaded)\n");
		return -ENOENT;
	}

	pr_info("loaded: mode=%s rp=%d mark=%d track=%d\n",
		mode_name(g_mode),
		g_rp_registered ? 1 : 0,
		fn_mark_running_process ? 1 : 0,
		fn_track_throne ? 1 : 0);
	return 0;
}

static void __exit ksu_mgr_switch_exit(void)
{
	bool need_recrown = false;
	bool had_override = false;

	/*
	 * Strict teardown order to prevent deadlock or UAF:
	 * 1. Mark exiting so ret_handler / workqueue become no-ops.
	 * 2. Unregister kretprobe.
	 * 3. Cancel/drain queued work synchronously.
	 * 4. Clear state under g_lock.
	 * 5. Re-crown and refresh marks outside g_lock.
	 */
	atomic_set(&g_exiting, 1);

#ifdef CONFIG_KPROBES
	if (g_rp_registered) {
		unregister_kretprobe(&g_rp);
		g_rp_registered = false;
	}
#endif

	cancel_work_sync(&g_restore_work);

	mutex_lock(&g_lock);
	if (READ_ONCE(g_target_uid) != 0) {
		had_override = true;
		need_recrown = clear_target_locked();
	}
	mutex_unlock(&g_lock);

	if (need_recrown && fn_track_throne)
		call_track_throne(false);
	if (had_override)
		call_mark_running_process();

	pr_info("unloaded (restored=%d)\n", had_override ? 1 : 0);
}

module_init(ksu_mgr_switch_init);
module_exit(ksu_mgr_switch_exit);

MODULE_LICENSE("Dual MIT/GPL");
MODULE_AUTHOR("KsuSwitch");
MODULE_DESCRIPTION("KernelSU companion LKM for dynamic manager switching");
