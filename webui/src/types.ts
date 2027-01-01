export type BackendId = "proc_profile" | "dynamic_manager" | "debug_param" | "companion_lkm";
export type ProbeState = "ready" | "conflict" | "unsupported" | "error";
export type CompatLevel = "native" | "compatible" | "version_mismatch" | "risky";

export interface CandidateApp {
  package: string;
  user_id: number;
  uid: number;
  appid: number;
  version_code: string;
  label?: string;
  current: boolean;
  family: string | null;
  evidence: string[];
  signature: "known" | "local" | "mismatch" | "unknown" | "failed";
  compat: CompatLevel;
  compat_warnings: string[];
  sig_valid_for_ksu: boolean;
  shared_uid: boolean;
}

export interface BackendProbe {
  id: BackendId;
  state: ProbeState;
  reason: string;
  supports_multi_user: boolean;
  persists_across_rescan: boolean;
  detail: string | null;
}

export interface LkmStatus {
  loaded: boolean;
  uid: number;
  mode: "multi_sig" | "single_appid" | null;
  reg: boolean;
  unreg: boolean;
  set_appid: boolean;
  rp: boolean;
  mark: boolean;
  track: boolean;
  restore_count: number;
  lock_on_rescan: boolean;
  matched_ko: string | null;
  matched_kmi: string | null;
}

export interface KernelCaps {
  ksu_version: number;
  uapi_version: number | null;
  features_max: number;
  flags: number;
  full_version: string | null;
  hook_type: string | null;
  backend_id: BackendId | null;
  lkm_mode: "multi_sig" | "single_appid" | null;
}

export interface KmiInfo {
  release: string;
  kmi: string | null;
  candidates: string[];
}

export interface TrialView {
  id: string;
  package: string;
  uid: number;
  backend: BackendId;
  remaining_ms: number;
}

export interface StateView {
  trial: TrialView | null;
  confirmed: {
    package: string;
    uid: number;
    user_id: number;
    backend: BackendId;
  } | null;
  baseline: string | null;
  active_backend: BackendId | null;
  recovering: boolean;
  failures: number;
}

export interface ConfigView {
  preferred_backend: BackendId | null;
  boot_fail_limit: number;
}

export interface Status {
  version: string;
  user_id: number;
  kernel: string;
  kmi: KmiInfo;
  caps: KernelCaps | null;
  profile:
    | { status: "absent" }
    | { status: "error"; message: string }
    | {
        status: "available";
        primary: {
          package: string;
          profile: string;
          version_code: number;
          feature_max: number;
        };
      };
  current: string | null;
  current_appid: number | null;
  backend: BackendId | null;
  preferred_backend: BackendId | null;
  probes: BackendProbe[];
  lkm: LkmStatus | null;
  config: ConfigView;
  state: StateView;
  apps: CandidateApp[];
  all_apps_count: number;
  skipped: number;
}

export interface Inspection {
  app: {
    package: string;
    user_id: number;
    uid: number;
    appid: number;
    version_code: string;
  };
  apk: {
    verified_schemes: string[];
    signer_sha256: string[];
    v2_cert_size: number | null;
    v2_cert_sha256: string | null;
    sig_valid_for_ksu: boolean;
  };
  sdk: number;
  shared_uid_packages: string[];
  known_family: string | null;
  locally_registered: boolean;
}
