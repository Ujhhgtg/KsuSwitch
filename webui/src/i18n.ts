type Lang = "zh-CN" | "zh-Hant" | "en";

const messages: Record<string, readonly [zhCN: string, zhHant: string, en: string]> = {
  // Evidence & signatures
  current: ["当前生效", "目前生效", "Current"],
  registered: ["本地登记", "本機登記", "Registered"],
  package_match: ["已知包名", "已知套件名", "Known package"],
  package_hint: ["包名特征", "套件名特徵", "Package hint"],
  bundled_daemon: ["含 libksud.so", "含 libksud.so", "libksud.so"],
  known: ["已知签名", "已知簽章", "Known signer"],
  local: ["本地登记", "本機登記", "Local signer"],
  mismatch: ["签名不匹配", "簽章不相符", "Signer mismatch"],
  failed: ["验签失败", "驗簽失敗", "Verify failed"],
  unknown: ["未知签名", "未知簽章", "Unknown signer"],

  // Compat levels & warnings
  compat_native: ["原生匹配", "原生相符", "Native"],
  compat_compatible: ["兼容", "相容", "Compatible"],
  compat_version_mismatch: ["版本差异", "版本差異", "Version mismatch"],
  compat_risky: ["需确认", "需確認", "Risky"],
  warn_shared_uid: [
    "存在共享 UID，切换将同时影响同 UID 应用",
    "存在共用 UID，切換將同時影響同 UID 應用程式",
    "Shared UID: peer apps share manager privilege",
  ],
  warn_sig_unverified: [
    "APK 签名未通过校验",
    "APK 簽章未通過驗證",
    "APK signature verification failed",
  ],
  warn_v2_required: [
    "dynamic_manager 需要单签名者 v2 证书",
    "dynamic_manager 需要單一簽署者 v2 憑證",
    "dynamic_manager requires a single-signer v2 certificate",
  ],
  warn_no_daemon: [
    "未检测到 libksud.so，可能不是标准管理器",
    "未偵測到 libksud.so，可能不是標準管理器",
    "libksud.so not found in APK",
  ],
  warn_version_mismatch: [
    "内核版本低于该管理器建议基线",
    "核心版本低於該管理器建議基線",
    "KernelSU version is below manager baseline",
  ],
  warn_uapi_mismatch: [
    "内核 UAPI 版本低于该管理器要求",
    "核心 UAPI 版本低於該管理器要求",
    "KernelSU UAPI version is below requirement",
  ],
  warn_unknown_signer: [
    "未知签名者，切换前需先核对指纹并本地登记",
    "未知簽署者，切換前需先核對指紋並於本機登記",
    "Unknown signer; inspect fingerprints and register first",
  ],

  // Backends & probe reasons
  backend_auto: ["自动", "自動", "Auto"],
  backend_short_proc_profile: ["Proc", "Proc", "Proc"],
  backend_short_dynamic_manager: ["Dynamic", "Dynamic", "Dynamic"],
  backend_short_debug_param: ["Debug", "Debug", "Debug"],
  backend_short_companion_lkm: ["LKM", "LKM", "LKM"],
  proc_profile: ["主配置 (proc_profile)", "主設定檔 (proc_profile)", "Primary Profile"],
  dynamic_manager: ["动态管理器 (dynamic_manager)", "動態管理器 (dynamic_manager)", "Dynamic Manager"],
  debug_param: ["调试参数 (debug_param)", "除錯參數 (debug_param)", "Debug Param"],
  companion_lkm: ["伴生 LKM (companion_lkm)", "伴生 LKM (companion_lkm)", "Companion LKM"],
  state_ready: ["可用", "可用", "Ready"],
  state_conflict: ["冲突", "衝突", "Conflict"],
  state_unsupported: ["不支持", "不支援", "Unsupported"],
  state_error: ["异常", "異常", "Error"],
  profile_ready: [
    "检测到 /proc/kernelsu_manager",
    "偵測到 /proc/kernelsu_manager",
    "/proc/kernelsu_manager available",
  ],
  profile_absent: [
    "未提供 /proc/kernelsu_manager",
    "未提供 /proc/kernelsu_manager",
    "/proc/kernelsu_manager absent",
  ],
  profile_invalid: [
    "主配置节点不可读或格式异常",
    "主設定檔節點無法讀取或格式異常",
    "Unreadable or unrecognized profile node",
  ],
  dynamic_ready: [
    "支持 BakaSU 动态管理器 ioctl",
    "支援 BakaSU 動態管理器 ioctl",
    "BakaSU dynamic manager ioctl ready",
  ],
  dynamic_absent: [
    "内核不支持动态管理器 ioctl",
    "核心不支援動態管理器 ioctl",
    "Dynamic manager ioctl unavailable",
  ],
  dynamic_conflict: [
    "检测到用户已有动态签名配置，保持原状",
    "偵測到使用者已有動態簽章設定，保持原狀",
    "Existing user dynamic config preserved",
  ],
  dynamic_finasu_list: [
    "检测到 FinaSU 列表协议（暂跳过）",
    "偵測到 FinaSU 清單協定（暫時略過）",
    "FinaSU list protocol detected (skipped)",
  ],
  dynamic_unknown: [
    "无法确认动态配置状态",
    "無法確認動態設定狀態",
    "Dynamic manager status unknown",
  ],
  debug_ready: [
    "检测到 ksu_debug_manager_appid（跨用户）",
    "偵測到 ksu_debug_manager_appid（跨使用者）",
    "ksu_debug_manager_appid ready (all users)",
  ],
  debug_absent: [
    "非 CONFIG_KSU_DEBUG 构建",
    "非 CONFIG_KSU_DEBUG 建置",
    "CONFIG_KSU_DEBUG unavailable",
  ],
  debug_unreadable: [
    "调试参数不可读",
    "除錯參數無法讀取",
    "Debug parameter unreadable",
  ],
  lkm_loaded: ["伴生 LKM 已加载运行", "伴生 LKM 已載入執行", "Companion LKM loaded"],
  lkm_ready: [
    "已匹配内置 KMI .ko（切换时按需加载）",
    "已相符內建 KMI .ko（切換時按需載入）",
    "Matching KMI .ko ready (on-demand)",
  ],
  lkm_ko_missing: [
    "缺少匹配当前 KMI 的 .ko 模块",
    "缺少符合目前 KMI 的 .ko 模組",
    "No matching KMI .ko bundled",
  ],
  lkm_absent: ["伴生 LKM 未加载", "伴生 LKM 未載入", "Companion LKM not loaded"],
  lkm_load_failed: [
    "伴生 LKM 加载失败（请检查 dmesg）",
    "伴生 LKM 載入失敗（請檢查 dmesg）",
    "Failed to load companion LKM (check dmesg)",
  ],
  lkm_status_missing: [
    "LKM 加载后未暴露 sysfs 控制面",
    "LKM 載入後未提供 sysfs 控制介面",
    "LKM loaded without sysfs control plane",
  ],
  driver_unavailable: [
    "无法打开 KernelSU 驱动 fd",
    "無法開啟 KernelSU 驅動 fd",
    "KernelSU driver fd unavailable",
  ],

  // Errors
  missing_host: [
    "请从 KernelSU 管理器打开模块 WebUI",
    "請從 KernelSU 管理器開啟模組 WebUI",
    "Open this WebUI from KernelSU Manager",
  ],
  timeout: ["命令响应超时，请重试", "指令回應逾時，請重試", "Command timed out, please retry"],
  operation_failed: ["操作失败", "操作失敗", "Operation failed"],
  invalid_input: ["输入参数无效", "輸入參數無效", "Invalid input"],
  invalid_uid: ["目标 UID 不是普通应用", "目標 UID 不是一般應用程式", "Target UID is not an ordinary app"],
  state_invalid: ["状态文件损坏", "狀態檔案損毀", "Corrupted state file"],
  manager_missing: ["未找到目标应用", "找不到目標應用程式", "Target app not found"],
  uid_mismatch: [
    "应用数据目录 UID 与包管理服务不一致",
    "應用程式資料目錄 UID 與套件管理服務不一致",
    "Data dir UID mismatches PackageManager",
  ],
  no_backend: [
    "当前内核没有可用的切换后端",
    "目前核心沒有可用的切換後端",
    "No ready switch backend on this kernel",
  ],
  unknown_backend: ["未知后端", "未知後端", "Unknown backend"],
  signer_required: [
    "此后端需要已知或已登记签名",
    "此後端需要已知或已登記的簽章",
    "Known or registered signer required",
  ],
  registration_required: [
    "未知签名需先核对指纹并登记",
    "未知簽章需先核對指紋並登記",
    "Register this unknown signer before switching",
  ],
  v2_sig_required: [
    "该后端需要 APK v2 单证书签名",
    "該後端需要 APK v2 單憑證簽章",
    "Backend requires single-cert APK v2 signature",
  ],
  v2_cert_size_invalid: [
    "v2 证书长度超出 KernelSU 限制",
    "v2 憑證長度超出 KernelSU 限制",
    "v2 certificate size out of KernelSU range",
  ],
  readback_mismatch: [
    "内核读回状态与目标不一致",
    "核心讀回狀態與目標不一致",
    "Kernel readback mismatch",
  ],
  trial_busy: [
    "已有正在进行的试用或恢复任务",
    "已有進行中的試用或還原工作",
    "Another trial or recovery is in progress",
  ],
  baseline_missing: [
    "无法验证默认管理器，请先检查其安装状态",
    "無法驗證預設管理器，請先檢查其安裝狀態",
    "Cannot verify the default manager. Check its installation.",
  ],
  rollback_pending: [
    "回滚尚未完成，请刷新或重试恢复",
    "回滾尚未完成，請重新整理或重試還原",
    "Rollback is still pending. Refresh or retry recovery.",
  ],
  already_active: [
    "该应用已是当前生效管理器",
    "該應用程式已是目前的生效管理器",
    "Already the active manager",
  ],
  stale_trial: ["试用已变更，请刷新", "試用狀態已變更，請重新整理", "Trial state changed, refresh"],
  trial_expired: ["试用已超时并自动回滚", "試用已逾時並自動回滾", "Trial expired and rolled back"],
  no_trial: ["当前没有待确认的试用", "目前沒有待確認的試用", "No pending trial"],
  external_change: [
    "检测到外部修改，已停止操作",
    "偵測到外部修改，已停止操作",
    "External modification detected; aborted",
  ],
  timer_failed: [
    "无法启动后台超时 watchdog",
    "無法啟動背景逾時 watchdog",
    "Failed to start trial watchdog",
  ],
  identity_changed: [
    "应用签名已发生变化，请重新核验",
    "應用程式簽章已變更，請重新查驗",
    "APK signer changed; inspect again",
  ],

  // Tabs & Layout
  tab_managers: ["管理器", "管理器", "Managers"],
  tab_backends: ["后端与设置", "後端與設定", "Backends"],
  tab_system: ["环境", "環境", "System"],
  preview_badge: ["预览模式", "預覽模式", "Preview"],
  refresh: ["刷新", "重新整理", "Refresh"],
  close: ["关闭", "關閉", "Close"],
  current_title: ["当前生效管理器", "目前生效管理器", "Active manager"],
  no_current: ["未识别当前管理器", "未識別目前管理器", "No active manager"],
  active_backend: ["当前后端", "目前後端", "Backend"],
  no_backend_short: ["无可用后端", "無可用後端", "None"],
  metric_backend_label: ["当前调度后端", "目前調度後端", "Active backend"],
  metric_candidates_label: ["已发现候选管理器", "已發現候選管理器", "Detected managers"],
  quick_actions: ["恢复操作", "還原操作", "Recovery"],
  restore_default: ["恢复默认管理器", "還原預設管理器", "Restore default manager"],
  restore_desc: [
    "撤销模块切换并卸载伴生 LKM（如有）",
    "撤銷模組切換並卸載伴生 LKM（如有）",
    "Undo switch and unload companion LKM",
  ],
  restore_confirm: [
    "确定要恢复到模块切换前的默认管理器吗？",
    "確定要還原至模組切換前的預設管理器嗎？",
    "Restore the default manager used before switching?",
  ],
  restored_toast: ["已恢复默认管理器", "已還原預設管理器", "Default manager restored"],
  restored_previous: ["已回到上次确认的管理器 %s", "已回到上次確認的管理器 %s", "Restored previous manager %s"],
  confirmed_toast: ["已确认保留当前管理器", "已確認保留目前管理器", "Manager selection confirmed"],
  saved_toast: ["设置已保存", "設定已儲存", "Settings saved"],
  registered_toast: ["已登记为本地可信管理器", "已登記為本機可信管理器", "Registered as locally trusted"],
  forgotten_toast: ["已移除本地登记", "已移除本機登記", "Local registration removed"],

  // Trial Banner
  trial_banner_title: ["试用中 · 等待确认", "試用中 · 等待確認", "Trial active · Confirm required"],
  trial_banner_desc: [
    "请在目标管理器中点击确认，超时将自动回滚。",
    "請在目標管理器中點擊確認，逾時將自動回滾。",
    "Confirm inside the target manager before timeout or it rolls back automatically.",
  ],
  trial_confirm_btn: ["确认保留", "確認保留", "Confirm"],
  trial_cancel_btn: ["取消试用并回滚", "取消試用並回滾", "Roll back"],

  // Candidates & Manual Lookup
  candidates_heading: ["管理器候选", "管理器候選", "Manager candidates"],
  candidates_empty_title: ["未自动发现其他管理器", "未自動發現其他管理器", "No candidates found"],
  candidates_empty: [
    "可在下方按完整包名手动核验任意已安装应用。",
    "可在下方依完整套件名稱手動查驗任意已安裝應用程式。",
    "Enter an exact package name below to inspect any installed app.",
  ],
  manual_heading: ["手动核验与多用户", "手動查驗與多使用者", "Manual inspect & user"],
  manual_placeholder: [
    "输入完整包名，如 com.rifsxd.ksunext",
    "輸入完整套件名稱，如 com.rifsxd.ksunext",
    "Exact package name, e.g. com.rifsxd.ksunext",
  ],
  inspect_btn: ["核验", "查驗", "Inspect"],
  user_label: ["Android 用户 ID", "Android 使用者 ID", "Android user ID"],
  user_desc: [
    "切换扫描与核验的目标用户（主用户为 0）",
    "切換掃描與查驗的目標使用者（主使用者為 0）",
    "Target Android user for scanning (owner is 0)",
  ],
  load_user_btn: ["切换", "切換", "Load"],

  // Backends & Settings
  backends_heading: ["后端探测（按优先级）", "後端偵測（依優先順序）", "Backend probes (priority order)"],
  settings_heading: ["切换策略", "切換策略", "Switch policy"],
  preferred_backend_label: ["首选切换后端", "首選切換後端", "Preferred backend"],
  preferred_backend_desc: [
    "默认按侵入性最低顺序自动选择",
    "預設依侵入性最低順序自動選擇",
    "Automatically chooses the least-invasive ready backend by default",
  ],
  trial_duration_label: ["试用自动回滚时长", "試用自動回滾時長", "Trial rollback timeout"],
  trial_duration_desc: [
    "防止切错管理器导致失联，固定为 30 秒",
    "防止切錯管理器導致失聯，固定為 30 秒",
    "Auto-rolls back if unconfirmed in target manager (30s)",
  ],
  backend_auto_full: ["自动选择（按优先级）", "自動選擇（依優先順序）", "Auto (priority order)"],
  backend_auto_desc: [
    "按侵入性最低顺序自动探测可用后端",
    "依侵入性最低順序自動偵測可用後端",
    "Automatically probes ready backends in priority order",
  ],
  backend_dialog_title: ["指定切换后端", "指定切換後端", "Select switch backend"],
  cancel_btn: ["取消", "取消", "Cancel"],
  save_btn: ["保存", "儲存", "Save"],
  lkm_rescan_label: ["防重扫回弹 (kretprobe)", "防重掃回彈 (kretprobe)", "Rescan lock (kretprobe)"],
  lkm_rescan_desc: [
    "装卸 App 触发内核重扫时自动维持已选管理器",
    "安裝或解除安裝 App 觸發核心重掃時自動維持已選管理器",
    "Automatically re-applies selected manager after throne rescan",
  ],

  // System & Environment
  about_desc: [
    "为 KernelSU 增加多管理器支持，以免你需要使用某些神秘 AI Slop 分支。",
    "為 KernelSU 增加多管理器支援，以免你需要使用某些神秘 AI Slop 分支。",
    "Weaving multi-manager support into your KernelSU so you don't have to do it yourself or use sloppy forks.",
  ],
  env_heading: ["内核与 KernelSU", "核心與 KernelSU", "Kernel & KernelSU"],
  lkm_heading: ["伴生 LKM (ksu_mgr_switch)", "伴生 LKM (ksu_mgr_switch)", "Companion LKM"],
  kernel_label: ["内核版本", "核心版本", "Kernel release"],
  kmi_label: ["GKI KMI", "GKI KMI", "GKI KMI"],
  ksu_ver_label: ["KernelSU 版本", "KernelSU 版本", "KernelSU version"],
  ksu_uapi_label: ["UAPI / Hook", "UAPI / Hook", "UAPI / Hook"],
  lkm_state_label: ["模块状态", "模組狀態", "Module state"],
  lkm_mode_label: ["运行模式", "執行模式", "Mode"],
  lkm_kmi_label: ["匹配 KMI 模块", "符合的 KMI 模組", "Matched KMI"],
  lkm_rp_label: ["kretprobe / track", "kretprobe / track", "kretprobe / track"],
  lkm_restore_count: ["已拦截重扫次数", "已攔截重掃次數", "Rescan intercepts"],
  state_not_loaded: ["未加载（按需加载）", "未載入（按需載入）", "Not loaded (on-demand)"],
  state_loaded: ["已加载", "已載入", "Loaded"],
  state_not_bundled: ["未内置匹配模块", "未內建相符模組", "Not bundled"],

  // Dialog
  verify_loading: ["正在校验 APK 签名…", "正在驗證 APK 簽章…", "Verifying APK signature…"],
  verified_ok: ["APK 签名校验通过", "APK 簽章驗證通過", "APK signature verified"],
  uid_label: ["UID / AppID", "UID / AppID", "UID / AppID"],
  version_label: ["版本号", "版本號", "Version code"],
  scheme_label: ["签名方案", "簽章方案", "Signing schemes"],
  v2_cert_label: ["v2 证书大小", "v2 憑證大小", "v2 cert size"],
  fingerprint_label: ["签名证书 SHA-256", "簽章憑證 SHA-256", "Signing certificate SHA-256"],
  shared_uid_label: ["共享 UID 应用", "共用 UID 應用程式", "Shared UID peers"],
  switch_warning: [
    "切换后的管理器将获得完整的 KernelSU 内核控制权（等价 root）。",
    "切換後的管理器將獲得完整的 KernelSU 核心控制權（等同 root）。",
    "The selected manager receives full KernelSU root control.",
  ],
  switched_notice_trial: [
    "已切换至 %s。原管理器可能已失去 root 权限，请立即打开目标管理器进入 KsuSwitch WebUI 点击「确认保留」，否则倒计时结束后自动回滚。",
    "已切換至 %s。原管理器可能已失去 root 權限，請立即開啟目標管理器進入 KsuSwitch WebUI 點擊「確認保留」，否則倒數結束後將自動回滾。",
    "Switched to %s. This manager may have lost root access — open the target manager's KsuSwitch WebUI to confirm, or it will roll back automatically.",
  ],
  switched_notice_direct: [
    "已切换至 %s。原管理器可能已失去 root 权限，请打开目标管理器继续使用。",
    "已切換至 %s。原管理器可能已失去 root 權限，請開啟目標管理器繼續使用。",
    "Switched to %s. This manager may have lost root access — open the target manager to continue.",
  ],
  restored_notice: [
    "已恢复默认管理器。当前管理器可能已失去 root 权限，请打开原默认管理器。",
    "已還原預設管理器。目前管理器可能已失去 root 權限，請開啟原預設管理器。",
    "Default manager restored. This manager may have lost root access — open the default manager.",
  ],
  switch_btn: ["切换到此管理器", "切換至此管理器", "Switch manager"],
  switch_trial_suffix: [" · 试用 %ds", " · 試用 %ds", " · %ds trial"],
  register_checkbox: [
    "我已核对包名与全部签名证书 SHA-256",
    "我已核對套件名稱與全部簽章憑證 SHA-256",
    "I verified the package name and all SHA-256 fingerprints",
  ],
  register_btn: ["登记为本地可信", "登記為本機可信", "Register locally"],
  forget_btn: ["移除本地登记", "移除本機登記", "Forget signer"],
  already_current_btn: ["已是当前管理器", "已是目前的管理器", "Already active"],
};

export type Key = keyof typeof messages;

function detectLanguage(): Lang {
  const candidates = navigator.languages?.length ? navigator.languages : [navigator.language];
  for (const raw of candidates) {
    const lower = raw.toLowerCase();
    if (lower.startsWith("zh")) {
      if (
        lower.includes("hant") ||
        lower.includes("-tw") ||
        lower.includes("-hk") ||
        lower.includes("-mo")
      ) {
        return "zh-Hant";
      }
      return "zh-CN";
    }
    if (lower.startsWith("en")) return "en";
  }
  return "en";
}

const language: Lang = detectLanguage();
const langIndex = language === "zh-CN" ? 0 : language === "zh-Hant" ? 1 : 2;
document.documentElement.lang = language;

export function t(key: Key): string {
  return messages[key]?.[langIndex] ?? String(key);
}

export function label(code: string): string {
  return Object.hasOwn(messages, code) ? t(code) : code;
}

export function explain(stderr: string): string {
  try {
    const { code, detail } = JSON.parse(stderr);
    if (code && code !== "operation_failed" && Object.hasOwn(messages, code)) {
      return label(code);
    }
    return t("operation_failed") + (detail ? " · " + detail : "");
  } catch {
    return stderr || t("operation_failed");
  }
}

export function translatePage() {
  for (const el of document.querySelectorAll<HTMLElement>("[data-text]")) {
    const key = el.dataset.text;
    if (key && Object.hasOwn(messages, key)) el.textContent = t(key);
  }
  for (const el of document.querySelectorAll<HTMLElement>("[data-label]")) {
    const key = el.dataset.label;
    if (key && Object.hasOwn(messages, key)) {
      const text = t(key);
      el.setAttribute("aria-label", text);
      if (el instanceof HTMLInputElement) el.placeholder = text;
    }
  }
}
