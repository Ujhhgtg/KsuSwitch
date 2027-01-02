import "@material/web/button/filled-button.js";
import "@material/web/button/filled-tonal-button.js";
import "@material/web/button/text-button.js";
import "@material/web/iconbutton/icon-button.js";
import "@material/web/ripple/ripple.js";
import "@material/web/switch/switch.js";
import {
  Check,
  ChevronRight,
  CircleAlert,
  Cpu,
  Info,
  Layers,
  Lock,
  RefreshCw,
  RotateCcw,
  Search,
  Shield,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Terminal,
  Timer,
  Users,
  Wrench,
  X,
  createElement,
  createIcons,
} from "lucide";
import {
  applyManager,
  cancelTrial,
  confirmTrial,
  forgetSigner,
  getStatus,
  inspectApp,
  preview,
  registerSigner,
  restoreDefault,
  setLkmLock,
  updateConfig,
} from "./api.ts";
import { enableInsets } from "./bridge.ts";
import { label, t, translatePage } from "./i18n.ts";
import type { BackendId, CandidateApp, CompatLevel, ProbeState, Status } from "./types.ts";

type TabId = "managers" | "backends" | "system";

const byId = (id: string) => document.getElementById(id)!;
const dialog = byId("detail-dialog") as HTMLDialogElement;
const userInput = byId("user-input") as HTMLInputElement;
const manualPkg = byId("manual-pkg") as HTMLInputElement;
const lkmLockSwitch = byId("lkm-lock-switch") as HTMLElement & { selected: boolean; disabled: boolean };

let currentStatus: Status | null = null;
let activeUser = 0;
let activeTab: TabId = "managers";
let countdownTimer: ReturnType<typeof setInterval> | null = null;
let rollbackCheckTimer: ReturnType<typeof setTimeout> | null = null;
let initiatedTrial: string | null = null;
let expirationRefreshes = 0;
let titleTapCount = 0;
let titleTapTimer: ReturnType<typeof setTimeout> | null = null;

function rememberTrial(id: string | null) {
  initiatedTrial = id;
  try {
    if (id) sessionStorage.setItem("ksuswitch.trial", id);
    else sessionStorage.removeItem("ksuswitch.trial");
  } catch {
    // Some manager WebViews disable DOM storage.
  }
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
  className = ""
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function showError(msg: string | null) {
  byId("error").hidden = !msg;
  byId("error-text").textContent = msg ?? "";
}

function showNotice(msg: string | null) {
  byId("notice").hidden = !msg;
  byId("notice-text").textContent = msg ?? "";
}

function showToast(msg: string) {
  const stack = byId("toast-stack");
  const node = el("div", msg, "toast");
  stack.append(node);
  requestAnimationFrame(() => node.classList.add("visible"));
  setTimeout(() => {
    node.classList.remove("visible");
    setTimeout(() => node.remove(), 220);
  }, 2800);
}

function setLoading(loading: boolean) {
  byId("loading-line").hidden = !loading;
  byId("refresh").toggleAttribute("disabled", loading);
  byId("refresh").classList.toggle("spinning", loading);
}

function showTab(tab: TabId) {
  activeTab = tab;
  for (const name of ["managers", "backends", "system"] as const) {
    byId("view-" + name).hidden = name !== tab;
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
    if (btn.dataset.tab === tab) btn.setAttribute("aria-current", "page");
    else btn.removeAttribute("aria-current");
  }
  byId("title").textContent =
    tab === "managers" ? "KsuSwitch" : tab === "backends" ? t("tab_backends") : t("tab_system");
  window.scrollTo(0, 0);
}

function stopCountdown() {
  if (countdownTimer !== null) {
    clearInterval(countdownTimer);
    countdownTimer = null;
  }
  if (rollbackCheckTimer !== null) {
    clearTimeout(rollbackCheckTimer);
    rollbackCheckTimer = null;
  }
}

function compatBadgeClass(compat: CompatLevel): string {
  switch (compat) {
    case "native":
      return "badge success";
    case "compatible":
      return "badge primary";
    case "version_mismatch":
      return "badge warning";
    case "risky":
      return "badge danger";
  }
}

function probeBadgeClass(state: ProbeState): string {
  switch (state) {
    case "ready":
      return "badge success";
    case "conflict":
      return "badge warning";
    case "error":
      return "badge danger";
    case "unsupported":
      return "badge muted";
  }
}

function backendIcon(id: BackendId) {
  switch (id) {
    case "proc_profile":
      return Layers;
    case "dynamic_manager":
      return ShieldCheck;
    case "debug_param":
      return Terminal;
    case "companion_lkm":
      return Cpu;
  }
}

function infoRow(dtText: string, ddText: string, mono = false): HTMLDivElement {
  const wrap = document.createElement("div");
  wrap.append(el("dt", dtText));
  const dd = document.createElement("dd");
  if (mono) dd.append(el("code", ddText));
  else dd.textContent = ddText;
  wrap.append(dd);
  return wrap;
}

function openBackendDialog() {
  if (!currentStatus) return;
  const body = byId("dialog-body");
  byId("dialog-title").textContent = t("backend_dialog_title");

  let selected: BackendId | "auto" = currentStatus.config.preferred_backend ?? "auto";
  const probeMap = new Map(currentStatus.probes.map(p => [p.id, p]));

  const options: Array<{ value: BackendId | "auto"; title: string; desc: string }> = [
    { value: "auto", title: t("backend_auto_full"), desc: t("backend_auto_desc") },
    ...(
      ["proc_profile", "dynamic_manager", "debug_param", "companion_lkm"] as BackendId[]
    ).map(id => {
      const p = probeMap.get(id);
      const stateTag = p ? `[${label("state_" + p.state)}] ` : "";
      const detail = p?.detail ? ` (${p.detail})` : "";
      return {
        value: id,
        title: label(id),
        desc: stateTag + (p ? label(p.reason) + detail : ""),
      };
    }),
  ];

  const list = el("div", "", "radio-list");
  list.setAttribute("role", "radiogroup");
  const rows: HTMLLabelElement[] = [];

  for (const opt of options) {
    const item = el("label", "", "radio-item");
    item.dataset.checked = String(opt.value === selected);
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "preferred-backend";
    radio.value = opt.value;
    radio.checked = opt.value === selected;
    radio.onchange = () => {
      selected = opt.value;
      for (const r of rows) {
        r.dataset.checked = String(
          (r.querySelector("input") as HTMLInputElement).value === selected
        );
      }
    };
    const copy = el("span", "", "row-copy");
    copy.append(el("strong", opt.title), el("small", opt.desc));
    item.append(radio, copy, el("md-ripple"));
    rows.push(item);
    list.append(item);
  }

  const actions = el("div", "", "dialog-actions");
  const cancelBtn = document.createElement("md-text-button");
  cancelBtn.textContent = t("cancel_btn");
  cancelBtn.onclick = () => dialog.close();

  const saveBtn = document.createElement("md-filled-button");
  saveBtn.textContent = t("save_btn");
  saveBtn.onclick = async () => {
    try {
      saveBtn.toggleAttribute("disabled", true);
      showError(null);
      await updateConfig({ preferred_backend: selected });
      dialog.close();
      showToast(t("saved_toast"));
      await refresh(activeUser);
    } catch (err) {
      dialog.close();
      showError(String(err));
    }
  };

  actions.append(cancelBtn, saveBtn);
  body.replaceChildren(list, actions);
  dialog.showModal();
}

function renderTrial(data: Status) {
  stopCountdown();
  const banner = byId("trial-banner");
  const trial = data.state.trial;
  if (!trial) {
    rememberTrial(null);
    expirationRefreshes = 0;
    banner.hidden = true;
    return;
  }
  banner.hidden = false;
  byId("trial-meta").textContent = `${trial.package} · UID ${trial.uid} · ${label(trial.backend)}`;
  const deadline = Date.now() + trial.remaining_ms;
  const badge = byId("trial-countdown");
  const confirm = byId("trial-confirm");
  confirm.hidden = initiatedTrial === trial.id || data.state.recovering;
  function tick() {
    const remaining = Math.max(0, Math.ceil((deadline - Date.now()) / 1000));
    badge.textContent = `${remaining}s`;
    confirm.toggleAttribute("disabled", remaining === 0);
    if (remaining === 0) {
      stopCountdown();
      if (expirationRefreshes < 3) {
        expirationRefreshes++;
        rollbackCheckTimer = setTimeout(() => {
          void refresh(activeUser, initiatedTrial !== null);
        }, 1500);
      } else {
        showError(t("rollback_pending"));
      }
    }
  }
  if (trial.remaining_ms > 0) {
    expirationRefreshes = 0;
    countdownTimer = setInterval(tick, 500);
  }
  tick();

  confirm.onclick = async () => {
    try {
      showError(null);
      await confirmTrial(trial.id);
      showNotice(null);
      showToast(t("confirmed_toast"));
      await refresh(activeUser);
    } catch (err) {
      showError(String(err));
    }
  };

  byId("trial-cancel").onclick = async () => {
    try {
      showError(null);
      const state = await cancelTrial();
      renderTrial({ ...data, state });
      const previous = state.confirmed?.package;
      const message = previous ? t("restored_previous").replace("%s", previous) : t("restored_toast");
      showToast(message);
      showNotice(previous ? message : t("restored_notice"));
      await refresh(activeUser, true);
    } catch (err) {
      showError(String(err));
    }
  };
}

function renderCandidateRow(app: CandidateApp): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "list-row";

  const iconWrap = el("span", "", "row-symbol" + (app.current ? " primary" : ""));
  if (!preview) {
    const fallback = createElement(Smartphone);
    fallback.style.display = "none";
    const img = new Image();
    img.className = "app-icon-img";
    img.alt = "";
    img.decoding = "async";
    img.onerror = () => {
      img.remove();
      fallback.style.display = "";
      iconWrap.classList.remove("has-app-icon");
    };
    img.src = "ksu://icon/" + encodeURIComponent(app.package);
    iconWrap.classList.add("has-app-icon");
    iconWrap.append(img, fallback);
  } else {
    iconWrap.append(createElement(Smartphone));
  }

  const copy = el("span", "", "row-copy");
  copy.append(el("strong", app.label || app.family || app.package));
  copy.append(el("small", `${app.package} · UID ${app.uid}`, "mono"));

  const tags = el("div", "", "sub-tags");
  if (app.current) tags.append(el("span", t("current"), "badge success"));
  tags.append(el("span", label(app.signature), "sub-tag"));
  if (app.evidence.includes("bundled_daemon")) {
    tags.append(el("span", t("bundled_daemon"), "sub-tag"));
  }
  copy.append(tags);

  const trailing = el("span", "", "row-trailing");
  trailing.append(el("span", label("compat_" + app.compat), compatBadgeClass(app.compat)));

  const chev = createElement(ChevronRight);
  chev.classList.add("chevron");
  button.append(iconWrap, copy, trailing, chev, el("md-ripple"));
  button.onclick = () => void openInspectDialog(app.user_id, app.package, app);
  return button;
}

async function openInspectDialog(userId: number, pkg: string, candidate?: CandidateApp) {
  const body = byId("dialog-body");
  byId("dialog-title").textContent = candidate?.label || candidate?.family || pkg;
  body.replaceChildren(el("p", t("verify_loading")));
  dialog.showModal();

  try {
    const info = await inspectApp(userId, pkg);
    const nodes: HTMLElement[] = [];

    const summary = el("dl", "", "info-list");
    summary.append(
      infoRow("Package", info.app.package, true),
      infoRow(t("uid_label"), `${info.app.uid} (${info.app.appid})`, true),
      infoRow(t("version_label"), info.app.version_code, true),
      infoRow(t("scheme_label"), `${info.apk.verified_schemes.join(" / ")} · API ${info.sdk}`)
    );
    if (info.apk.v2_cert_size !== null) {
      summary.append(infoRow(t("v2_cert_label"), `${info.apk.v2_cert_size} B`, true));
    }
    nodes.push(summary);

    if (candidate?.compat_warnings.length) {
      const warnBox = el("div", "", "dialog-warn-box");
      for (const w of candidate.compat_warnings) {
        warnBox.append(el("p", label(w)));
      }
      nodes.push(warnBox);
    }

    nodes.push(el("div", t("fingerprint_label"), "dialog-section-title"));
    for (const digest of info.apk.signer_sha256) {
      nodes.push(el("code", digest, "dialog-code"));
    }

    if (info.shared_uid_packages.length > 0) {
      nodes.push(el("div", t("shared_uid_label"), "dialog-section-title"));
      for (const peer of info.shared_uid_packages) {
        nodes.push(el("code", peer, "dialog-code"));
      }
    }

    const st = currentStatus;
    const isCurrent = st?.current === pkg;
    const isKnownOrLocal = Boolean(info.known_family || info.locally_registered);
    const readyBackend = st?.backend ?? null;
    const actions = el("div", "", "dialog-actions");

    if (!info.known_family) {
      if (info.locally_registered) {
        const forgetBtn = document.createElement("md-text-button");
        forgetBtn.textContent = t("forget_btn");
        forgetBtn.onclick = async () => {
          try {
            await forgetSigner(pkg);
            dialog.close();
            showToast(t("forgotten_toast"));
            await refresh(activeUser);
          } catch (err) {
            showError(String(err));
          }
        };
        actions.append(forgetBtn);
      } else {
        const checkCard = el("label", "", "check-card");
        const checkbox = document.createElement("input");
        checkbox.type = "checkbox";
        checkCard.append(checkbox, el("span", t("register_checkbox")));
        nodes.push(checkCard);

        const regBtn = document.createElement("md-filled-tonal-button");
        regBtn.textContent = t("register_btn");
        regBtn.toggleAttribute("disabled", true);
        checkbox.onchange = () => regBtn.toggleAttribute("disabled", !checkbox.checked);
        regBtn.onclick = async () => {
          try {
            await registerSigner(userId, pkg, info.apk.signer_sha256);
            dialog.close();
            showToast(t("registered_toast"));
            await refresh(activeUser);
            await openInspectDialog(userId, pkg);
          } catch (err) {
            showError(String(err));
          }
        };
        actions.append(regBtn);
      }
    }

    if (isKnownOrLocal && readyBackend) {
      nodes.push(el("div", t("switch_warning"), "dialog-root-note"));
      const switchBtn = document.createElement("md-filled-button");
      const suffix = t("switch_trial_suffix").replace("%d", "30");
      switchBtn.textContent = isCurrent ? t("already_current_btn") : t("switch_btn") + suffix;
      switchBtn.toggleAttribute("disabled", isCurrent || Boolean(st?.state.trial || st?.state.recovering));
      switchBtn.onclick = async () => {
        try {
          switchBtn.toggleAttribute("disabled", true);
          showError(null);
          const nextState = await applyManager(pkg, userId, st?.config.preferred_backend);
          dialog.close();
          rememberTrial(nextState.trial?.id ?? null);
          if (currentStatus) {
            currentStatus.state = nextState;
            currentStatus.current = pkg;
            for (const item of currentStatus.apps) item.current = item.package === pkg;
            byId("current-name").textContent = pkg;
            byId("candidate-list").replaceChildren(...currentStatus.apps.map(renderCandidateRow));
            byId("restore-section").hidden = false;
            renderTrial(currentStatus);
          }
          const msgKey = nextState.trial ? "switched_notice_trial" : "switched_notice_direct";
          showNotice(t(msgKey).replace("%s", pkg));
        } catch (err) {
          dialog.close();
          showError(String(err));
        }
      };
      actions.append(switchBtn);
    }

    nodes.push(actions);
    body.replaceChildren(...nodes);
  } catch (err) {
    body.replaceChildren(el("div", String(err), "banner danger"));
  }
}

function renderBackends(data: Status) {
  const probeList = byId("probe-list");
  probeList.replaceChildren(
    ...data.probes.map(probe => {
      const row = el("div", "", "list-row");
      const sym = el(
        "span",
        "",
        "row-symbol" + (probe.state === "ready" ? " primary" : " plain")
      );
      sym.append(createElement(backendIcon(probe.id)));

      const copy = el("span", "", "row-copy");
      copy.append(el("strong", label(probe.id)));
      const detail = probe.detail ? ` · ${probe.detail}` : "";
      copy.append(el("small", label(probe.reason) + detail));

      const trailing = el("span", "", "row-trailing");
      trailing.append(el("span", label("state_" + probe.state), probeBadgeClass(probe.state)));

      row.append(sym, copy, trailing);
      return row;
    })
  );

  // Companion LKM Rescan Lock Switch
  const lkmSec = byId("lkm-settings-section");
  const lockRow = byId("lkm-lock-row");
  if (data.lkm?.loaded) {
    lkmSec.hidden = false;
    lockRow.dataset.checked = String(data.lkm.lock_on_rescan);
    lkmLockSwitch.selected = data.lkm.lock_on_rescan;
    lkmLockSwitch.disabled = false;
    lkmLockSwitch.onchange = async () => {
      const next = lkmLockSwitch.selected;
      lkmLockSwitch.disabled = true;
      try {
        await setLkmLock(next);
        showToast(t("saved_toast"));
        await refresh(activeUser);
      } catch (err) {
        showError(String(err));
        lkmLockSwitch.selected = !next;
      } finally {
        lkmLockSwitch.disabled = false;
      }
    };
  } else {
    lkmSec.hidden = true;
  }
}

function renderSystem(data: Status) {
  byId("about-version").textContent = `v${data.version}`;

  const envList = byId("env-info-list");
  const uapiText = data.caps
    ? [
        data.caps.uapi_version !== null ? `UAPI ${data.caps.uapi_version}` : null,
        data.caps.hook_type,
      ]
        .filter(Boolean)
        .join(" · ") || "—"
    : "—";
  const ksuVerText = data.caps
    ? `v${data.caps.ksu_version}${data.caps.full_version ? ` (${data.caps.full_version})` : ""}`
    : t("driver_unavailable");

  envList.replaceChildren(
    infoRow(t("kernel_label"), data.kernel, true),
    infoRow(t("kmi_label"), data.kmi.kmi || "—", true),
    infoRow(t("ksu_ver_label"), ksuVerText, true),
    infoRow(t("ksu_uapi_label"), uapiText)
  );

  const lkmList = byId("lkm-info-list");
  const lkm = data.lkm;
  const lkmState = !lkm
    ? t("state_not_bundled")
    : lkm.loaded
      ? t("state_loaded")
      : t("state_not_loaded");
  lkmList.replaceChildren(
    infoRow(t("lkm_state_label"), lkmState),
    infoRow(t("lkm_mode_label"), lkm?.mode || "—", true),
    infoRow(t("lkm_kmi_label"), lkm?.matched_kmi || "—", true),
    infoRow(
      t("lkm_rp_label"),
      lkm?.loaded ? `rp=${lkm.rp ? 1 : 0} · track=${lkm.track ? 1 : 0}` : "—",
      true
    ),
    infoRow(t("lkm_restore_count"), lkm ? String(lkm.restore_count) : "0", true)
  );
}

async function refresh(user: number, silentOnError = false) {
  setLoading(true);
  if (!silentOnError) showError(null);
  try {
    const data = await getStatus(user);
    if (initiatedTrial !== (data.state.trial?.id ?? null)) showNotice(null);
    currentStatus = data;
    activeUser = data.user_id;
    userInput.value = String(activeUser);

    byId("lkm-pill").hidden = !data.lkm?.loaded;

    const overview = byId("overview-card");
    overview.className = "runtime-overview" + (data.backend ? "" : " warning");
    const currentApp = data.apps.find(a => a.package === data.current);
    byId("current-name").textContent =
      currentApp?.label || currentApp?.family || data.current || t("no_current");

    const backendLabel = data.backend ? label(data.backend) : t("no_backend_short");
    const pkgSub = data.current ? `${data.current}` : "";
    const appidSub = data.current_appid !== null ? ` · appId ${data.current_appid}` : "";
    byId("current-details").textContent = pkgSub ? `${pkgSub}${appidSub}` : backendLabel;

    byId("metric-backend").textContent = data.backend
      ? label("backend_short_" + data.backend)
      : "—";
    byId("metric-candidates").textContent = String(data.apps.length);
    byId("candidates-count").textContent = `${data.apps.length} / ${data.all_apps_count}`;

    const canRestore = Boolean(
      data.state.confirmed || data.state.baseline || data.state.trial || data.state.recovering || data.lkm?.loaded
    );
    byId("restore-section").hidden = !canRestore;

    renderTrial(data);

    byId("candidates-empty").hidden = data.apps.length > 0;
    byId("candidate-list").replaceChildren(...data.apps.map(renderCandidateRow));

    renderBackends(data);
    renderSystem(data);
  } catch (err) {
    if (!silentOnError) {
      showError(String(err));
      byId("overview-card").className = "runtime-overview danger";
      byId("current-name").textContent = t("operation_failed");
    }
  } finally {
    setLoading(false);
  }
}

enableInsets();
translatePage();
createIcons({
  icons: {
    Check,
    ChevronRight,
    CircleAlert,
    Cpu,
    Info,
    Layers,
    Lock,
    RefreshCw,
    RotateCcw,
    Search,
    Shield,
    ShieldCheck,
    SlidersHorizontal,
    Terminal,
    Timer,
    Users,
    Wrench,
    X,
  },
});

if (preview) {
  const mode = byId("mode");
  mode.textContent = t("preview_badge");
  mode.hidden = false;
}

for (const btn of document.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
  btn.onclick = () => {
    titleTapCount = 0;
    showTab(btn.dataset.tab as TabId);
  };
}
byId("title").onclick = () => {
  if (activeTab !== "backends") return;
  titleTapCount += 1;
  if (titleTapTimer !== null) clearTimeout(titleTapTimer);
  if (titleTapCount >= 5) {
    titleTapCount = 0;
    titleTapTimer = null;
    openBackendDialog();
    return;
  }
  titleTapTimer = setTimeout(() => {
    titleTapCount = 0;
    titleTapTimer = null;
  }, 2000);
};
byId("dialog-close").onclick = () => dialog.close();
byId("refresh").onclick = () => void refresh(activeUser);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) void refresh(activeUser, initiatedTrial !== null);
});

byId("restore-btn").onclick = async () => {
  if (!window.confirm(t("restore_confirm"))) return;
  try {
    showError(null);
    await restoreDefault();
    rememberTrial(null);
    stopCountdown();
    byId("trial-banner").hidden = true;
    showToast(t("restored_toast"));
    showNotice(t("restored_notice"));
    await refresh(activeUser, true);
  } catch (err) {
    showError(String(err));
  }
};

const submitManual = () => {
  const pkg = manualPkg.value.trim();
  if (!pkg) return;
  void openInspectDialog(activeUser, pkg);
};
byId("manual-form").onsubmit = event => {
  event.preventDefault();
  submitManual();
};
byId("manual-inspect").onclick = submitManual;

const submitUser = () => {
  const uid = Number(userInput.value);
  if (Number.isSafeInteger(uid) && uid >= 0 && uid <= 42949) {
    void refresh(uid);
  }
};
byId("user-form").onsubmit = event => {
  event.preventDefault();
  submitUser();
};
byId("load-user").onclick = submitUser;

try {
  initiatedTrial = sessionStorage.getItem("ksuswitch.trial");
} catch {
  // In-memory tracking still covers navigation within this WebView.
}
showTab(activeTab);
void refresh(0);
