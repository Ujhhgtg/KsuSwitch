import { t, explain } from "./i18n.ts";

interface Packages {
  getPackagesInfo?: (packages: string) => string;
}

interface KernelSU extends Packages {
  exec(command: string, options: string, callback: string): void;
  pm?: () => Packages;
  enableEdgeToEdge?: (enabled: boolean) => void;
  enableInsets?: (enabled: boolean) => void;
}

declare global {
  interface Window {
    ksu?: KernelSU;
    [key: string]: unknown;
  }
}

const host = window.ksu;
let serial = 0;

export function enableInsets() {
  if (host?.enableEdgeToEdge) host.enableEdgeToEdge(true);
  else host?.enableInsets?.(true);
}

export function read<T>(args: string): Promise<T> {
  return new Promise((resolve, reject) => {
    if (!host?.exec) {
      reject(new Error(t("missing_host")));
      return;
    }
    const name = "ksuswitch_" + (++serial);
    const timeout = setTimeout(() => {
      delete window[name];
      reject(new Error(t("timeout")));
    }, 30_000);
    function cleanup() {
      clearTimeout(timeout);
      delete window[name];
    }
    window[name] = (errno: number, stdout: string, stderr: string) => {
      cleanup();
      try {
        if (Number(errno) !== 0) throw new Error(explain(stderr));
        resolve(JSON.parse(stdout));
      } catch (error) {
        reject(error);
      }
    };
    try {
      host.exec("/data/adb/modules/ksuswitch/bin/ksuswitch " + args, "{}", name);
    } catch (error) {
      cleanup();
      reject(error);
    }
  });
}

export function labels(packages: string[], user: number): Map<string, string> {
  const names = new Map<string, string>();
  try {
    const pm = host?.pm?.();
    const api = pm?.getPackagesInfo ? pm : host;
    const data = api?.getPackagesInfo?.(JSON.stringify(packages));
    if (!data) return names;
    for (const item of JSON.parse(data)) {
      if (typeof item.appLabel === "string" && Number(item.userId ?? 0) === user) {
        names.set(item.packageName, item.appLabel.trim());
      }
    }
  } catch {
    // Some hosts expose only exec. Package names remain available.
  }
  return names;
}
