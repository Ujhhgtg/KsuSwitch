import { labels, read } from "./bridge.ts";
import { t } from "./i18n.ts";
import type { BackendId, Inspection, StateView, Status } from "./types.ts";

export const preview = process.env.NODE_ENV !== "production" && !window.ksu?.exec;

function validatePackage(pkg: string) {
  if (!/^[a-zA-Z0-9_.]+$/.test(pkg)) throw new Error(t("invalid_input"));
}

function validateUser(user: number) {
  if (!Number.isSafeInteger(user) || user < 0 || user > 42949) {
    throw new Error(t("invalid_input"));
  }
}

const VALID_BACKENDS = new Set<string>([
  "proc_profile",
  "dynamic_manager",
  "debug_param",
  "companion_lkm",
]);

function validateBackend(backend: string) {
  if (!VALID_BACKENDS.has(backend)) throw new Error(t("unknown_backend"));
}

let previewState: Status | null = null;
let previewDeadline = 0;

function makePreviewStatus(user: number): Status {
  if (previewState && previewState.user_id === user) return previewState;
  const baseUid = user * 100000;
  previewState = {
    version: "0.1.0-dev",
    user_id: user,
    kernel: "6.6.56-android15-8-g1234abcd",
    kmi: {
      release: "6.6.56-android15-8-g1234abcd",
      kmi: "android15-6.6",
      candidates: ["android15-6.6-kg8", "android15-6.6"],
    },
    caps: {
      ksu_version: 32000,
      uapi_version: 7,
      features_max: 2,
      flags: 1,
      full_version: "v3.3.2-release",
      hook_type: "Kprobes",
      backend_id: "companion_lkm",
      lkm_mode: "single_appid",
    },
    profile: { status: "absent" },
    current: "me.weishu.kernelsu",
    current_appid: 10201,
    backend: "companion_lkm",
    preferred_backend: null,
    probes: [
      { id: "proc_profile", state: "unsupported", reason: "profile_absent", supports_multi_user: true, persists_across_rescan: true, detail: null },
      { id: "dynamic_manager", state: "unsupported", reason: "dynamic_absent", supports_multi_user: true, persists_across_rescan: true, detail: null },
      { id: "debug_param", state: "unsupported", reason: "debug_absent", supports_multi_user: false, persists_across_rescan: false, detail: null },
      { id: "companion_lkm", state: "ready", reason: "lkm_ready", supports_multi_user: false, persists_across_rescan: true, detail: "android15-6.6" },
    ],
    lkm: {
      loaded: false,
      uid: 0,
      mode: null,
      reg: false,
      unreg: false,
      set_appid: false,
      rp: false,
      mark: false,
      track: false,
      restore_count: 0,
      lock_on_rescan: true,
      matched_ko: "/data/adb/modules/ksuswitch/ko/ksu_mgr_switch-android15-6.6.ko",
      matched_kmi: "android15-6.6",
    },
    config: { preferred_backend: null, boot_fail_limit: 3 },
    state: { trial: null, confirmed: null, baseline: null, active_backend: null, recovering: false, failures: 0 },
    apps: [
      {
        package: "me.weishu.kernelsu",
        label: "KernelSU",
        user_id: user,
        uid: baseUid + 10201,
        appid: 10201,
        version_code: "32000",
        current: true,
        family: "KernelSU",
        evidence: ["current", "package_match", "bundled_daemon"],
        signature: "known",
        compat: "native",
        compat_warnings: [],
        sig_valid_for_ksu: true,
        shared_uid: false,
      },
      {
        package: "com.rifsxd.ksunext",
        label: "KernelSU Next",
        user_id: user,
        uid: baseUid + 10202,
        appid: 10202,
        version_code: "12800",
        current: false,
        family: "KernelSU-Next",
        evidence: ["package_match", "bundled_daemon"],
        signature: "known",
        compat: "compatible",
        compat_warnings: [],
        sig_valid_for_ksu: true,
        shared_uid: false,
      },
      {
        package: "org.custom.ksu.fork",
        label: "Custom Fork",
        user_id: user,
        uid: baseUid + 10203,
        appid: 10203,
        version_code: "12500",
        current: false,
        family: null,
        evidence: ["bundled_daemon"],
        signature: "unknown",
        compat: "risky",
        compat_warnings: ["warn_unknown_signer"],
        sig_valid_for_ksu: true,
        shared_uid: false,
      },
    ],
    all_apps_count: 142,
    skipped: 0,
  };
  return previewState;
}

export async function getStatus(user: number): Promise<Status> {
  validateUser(user);
  if (process.env.NODE_ENV !== "production" && preview) {
    const state = makePreviewStatus(user);
    if (state.state.trial) {
      state.state.trial.remaining_ms = Math.max(0, previewDeadline - Date.now());
      if (state.state.trial.remaining_ms === 0) await cancelTrial();
    }
    return structuredClone(state);
  }
  const data = await read<Status>(`status ${user}`);
  const names = labels(
    data.apps.map(app => app.package),
    user
  );
  for (const app of data.apps) {
    app.label = names.get(app.package) || app.family || undefined;
  }
  return data;
}

export async function inspectApp(userId: number, pkg: string): Promise<Inspection> {
  validateUser(userId);
  validatePackage(pkg);
  if (process.env.NODE_ENV !== "production" && preview) {
    const st = makePreviewStatus(userId);
    const found = st.apps.find(a => a.package === pkg);
    return {
      app: {
        package: pkg,
        user_id: userId,
        uid: found?.uid ?? userId * 100000 + 10299,
        appid: found?.appid ?? 10299,
        version_code: found?.version_code ?? "12000",
      },
      sdk: 35,
      shared_uid_packages: [],
      known_family: found?.family ?? null,
      locally_registered: found?.signature === "local",
      apk: {
        verified_schemes: ["v2", "v3"],
        signer_sha256: ["c371061b19d8c7d7d6133c6a9bafe198fa944e50c1b31c9d8daa8d7f1fc2d2d6"],
        v2_cert_size: 822,
        v2_cert_sha256: "c371061b19d8c7d7d6133c6a9bafe198fa944e50c1b31c9d8daa8d7f1fc2d2d6",
        sig_valid_for_ksu: true,
      },
    };
  }
  return read<Inspection>(`inspect ${userId} ${pkg}`);
}

export async function registerSigner(userId: number, pkg: string, hashes: string[]): Promise<void> {
  validateUser(userId);
  validatePackage(pkg);
  const joined = hashes.join(",");
  if (!/^[0-9a-f,]+$/.test(joined)) throw new Error(t("invalid_input"));
  if (process.env.NODE_ENV !== "production" && preview) {
    const st = makePreviewStatus(userId);
    const app = st.apps.find(a => a.package === pkg);
    if (app) {
      app.signature = "local";
      app.compat = "compatible";
      app.compat_warnings = [];
      if (!app.evidence.includes("registered")) app.evidence.push("registered");
    }
    return;
  }
  await read(`register ${userId} ${pkg} ${joined}`);
}

export async function forgetSigner(pkg: string): Promise<void> {
  validatePackage(pkg);
  if (process.env.NODE_ENV !== "production" && preview) {
    if (previewState) {
      const app = previewState.apps.find(a => a.package === pkg);
      if (app) {
        app.signature = "unknown";
        app.compat = "risky";
        app.compat_warnings = ["warn_unknown_signer"];
        app.evidence = app.evidence.filter(e => e !== "registered");
      }
    }
    return;
  }
  await read(`forget ${pkg}`);
}

export async function applyManager(
  pkg: string,
  userId: number,
  backend?: BackendId | null
): Promise<StateView> {
  validateUser(userId);
  validatePackage(pkg);
  if (process.env.NODE_ENV !== "production" && preview) {
    const st = makePreviewStatus(userId);
    const target = st.apps.find(a => a.package === pkg);
    if (target) {
      previewDeadline = Date.now() + 30_000;
      st.state.trial = {
        id: "preview-trial-1",
        package: pkg,
        uid: target.uid,
        backend: backend || st.backend || "companion_lkm",
        remaining_ms: 30_000,
      };
      st.current = pkg;
      if (st.lkm) {
        st.lkm.loaded = true;
        st.lkm.mode = "single_appid";
        st.lkm.uid = target.uid;
        st.lkm.rp = true;
        st.lkm.set_appid = true;
        st.lkm.mark = true;
        st.lkm.track = true;
      }
      for (const a of st.apps) a.current = a.package === pkg;
    }
    return structuredClone(st.state);
  }
  if (backend) validateBackend(backend);
  const backendFlag = backend ? ` --backend ${backend}` : "";
  return read<StateView>(`apply ${pkg} --user ${userId}${backendFlag}`);
}

export async function cancelTrial(): Promise<StateView> {
  if (process.env.NODE_ENV !== "production" && preview) {
    if (!previewState) throw new Error(t("no_trial"));
    const prev = previewState.state.confirmed;
    if (prev) {
      previewState.state.trial = null;
      previewState.current = prev.package;
      if (previewState.lkm) previewState.lkm.uid = prev.uid;
      for (const a of previewState.apps) a.current = a.package === prev.package;
    } else await restoreDefault();
    return structuredClone(previewState.state);
  }
  const result = await read<{ state: StateView }>("cancel");
  return result.state;
}

export async function confirmTrial(trialId: string): Promise<void> {
  if (!/^[a-zA-Z0-9_-]+$/.test(trialId)) throw new Error(t("invalid_input"));
  if (process.env.NODE_ENV !== "production" && preview) {
    if (previewState?.state.trial) {
      const tr = previewState.state.trial;
      previewState.state.confirmed = {
        package: tr.package,
        uid: tr.uid,
        user_id: previewState.user_id,
        backend: tr.backend,
      };
      previewState.state.baseline = "me.weishu.kernelsu";
      previewState.state.active_backend = tr.backend;
      previewState.state.trial = null;
    }
    return;
  }
  await read(`confirm ${trialId}`);
}

export async function restoreDefault(): Promise<void> {
  if (process.env.NODE_ENV !== "production" && preview) {
    if (previewState) {
      previewState.state.trial = null;
      previewState.state.confirmed = null;
      previewState.state.baseline = null;
      previewState.state.active_backend = null;
      previewState.current = "me.weishu.kernelsu";
      if (previewState.lkm) {
        previewState.lkm.loaded = false;
        previewState.lkm.uid = 0;
      }
      for (const a of previewState.apps) a.current = a.package === "me.weishu.kernelsu";
    }
    return;
  }
  await read("restore");
}

export async function updateConfig(opts: {
  preferred_backend?: BackendId | "auto";
}): Promise<void> {
  if (process.env.NODE_ENV !== "production" && preview) {
    if (previewState && opts.preferred_backend !== undefined) {
      previewState.config.preferred_backend =
        opts.preferred_backend === "auto" ? null : opts.preferred_backend;
    }
    return;
  }
  const parts = ["config set"];
  if (opts.preferred_backend !== undefined) {
    if (opts.preferred_backend !== "auto") validateBackend(opts.preferred_backend);
    parts.push("--preferred-backend", opts.preferred_backend);
  }
  await read(parts.join(" "));
}

export async function setLkmLock(enabled: boolean): Promise<void> {
  if (process.env.NODE_ENV !== "production" && preview) {
    if (previewState?.lkm) previewState.lkm.lock_on_rescan = enabled;
    return;
  }
  await read(`lkm-lock ${enabled ? 1 : 0}`);
}
