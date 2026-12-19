import { useEffect, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { checkForUpdate, installUpdate, onUpdatesChanged, openReleasePage, updateStatus } from "../lib/ipc";
import type { AppSettings, UpdateStatus } from "../types";
import { Icon } from "./icons";
import { fetchedLabel } from "./PricesSheet";
import { IS_MAC } from "./RelayGuide";
import { Button, Field, IconButton, Notice, Switch } from "./ui";

/** Update status, kept current while mounted (checks and installs report through `updates://changed`). */
export function useUpdateStatus(): [UpdateStatus | null, (next: UpdateStatus) => void, string | null] {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const load = () => {
      updateStatus()
        .then((s) => {
          if (!live) return;
          setStatus(s);
          setError(null);
        })
        .catch((e: unknown) => live && setError(String(e)));
    };
    load();
    const off = onUpdatesChanged(load);
    return () => {
      live = false;
      void off.then((un) => un());
    };
  }, []);
  return [status, setStatus, error];
}

function Note({ children }: { children: ReactNode }) {
  return <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{children}</p>;
}

/** Percent downloaded, when the size is known. */
function percent(status: UpdateStatus): number | null {
  if (!status.total_bytes) return null;
  return Math.min(100, Math.floor((status.downloaded_bytes / status.total_bytes) * 100));
}

/** Run an install; a rejection becomes a message, success usually ends in a restart. */
function useInstall(): [() => void, string | null, boolean] {
  const [error, setError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const run = () => {
    setError(null);
    setStarting(true);
    installUpdate()
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setStarting(false));
  };
  return [run, error, starting];
}

type SaveFn = (patch: Partial<AppSettings>) => Promise<boolean>;

/** The rows of Settings → General → Updates (the card around them is Settings'). */
export function UpdatesSettings({ settings, save }: { settings: AppSettings; save: SaveFn }) {
  const { t, lang } = useT();
  const [status, setStatus, statusError] = useUpdateStatus();
  const [install, installError, starting] = useInstall();
  const [checkError, setCheckError] = useState<string | null>(null);
  const check = () => {
    setCheckError(null);
    checkForUpdate()
      .then(setStatus)
      .catch((e: unknown) => setCheckError(String(e)));
  };
  const installing = (status?.installing ?? false) || starting;
  const checking = status?.checking ?? false;
  const available = status?.available ?? null;
  const pct = status ? percent(status) : null;
  const line = !status
    ? ""
    : checking
      ? t("settings.updates.checking")
      : available
        ? t("settings.updates.available", { version: available.version, current: status.current })
        : status.checked_ms
          ? t("settings.updates.upToDate", { current: status.current, when: fetchedLabel(status.checked_ms, lang) })
          : t("settings.updates.version", { current: status.current });
  const problem = installError ?? checkError ?? statusError ?? status?.error ?? null;
  return (
    <>
      <Switch
        label={t("settings.updates.auto")}
        hint={t("settings.updates.autoHint")}
        checked={settings.update_check}
        onChange={(v) => void save({ update_check: v })}
      />
      <Field label={line}>
        <Button
          size="sm"
          variant="secondary"
          icon={<Icon.Refresh />}
          busy={checking}
          disabled={!status || checking || installing}
          onClick={check}
        >
          {t("settings.updates.check")}
        </Button>
      </Field>
      {status && available && (
        <div className="flex flex-wrap items-center gap-2 pt-1">
          {status.install === "in_app" ? (
            <>
              <Button variant="primary" size="sm" busy={installing} disabled={installing} onClick={install}>
                {installing
                  ? pct !== null
                    ? t("settings.updates.downloading", { percent: pct })
                    : t("settings.updates.installing")
                  : t("settings.updates.install")}
              </Button>
              <Button size="sm" variant="secondary" onClick={() => void openReleasePage(available.version)}>
                {t("settings.updates.whatsNew")}
              </Button>
            </>
          ) : (
            <Button variant="primary" size="sm" icon={<Icon.Download />} onClick={() => void openReleasePage(available.version)}>
              {t("settings.updates.download")}
            </Button>
          )}
        </div>
      )}
      {status && available && status.install === "download" && <Note>{t("settings.updates.manualNote")}</Note>}
      {status && available && status.install === "in_app" && IS_MAC && <Note>{t("settings.updates.macNote")}</Note>}
      {problem && (
        <Notice tone="destructive" className="mt-1">
          {problem}
        </Notice>
      )}
    </>
  );
}

const DISMISSED_KEY = "yardmaster.updateDismissed";

function readDismissed(): string | null {
  try {
    return localStorage.getItem(DISMISSED_KEY);
  } catch {
    return null;
  }
}

/** The popover's one-line "a new version is available" notice, hidden per version with "Not now". */
export function UpdateBanner() {
  const { t } = useT();
  const [status] = useUpdateStatus();
  const [install, installError, starting] = useInstall();
  const [dismissed, setDismissed] = useState<string | null>(readDismissed);
  const available = status?.available ?? null;
  if (!status || !available || dismissed === available.version) return null;
  const installing = status.installing || starting;
  const pct = percent(status);
  const dismiss = () => {
    try {
      localStorage.setItem(DISMISSED_KEY, available.version);
    } catch {
      // storage unavailable: hide for this session only
    }
    setDismissed(available.version);
  };
  // Only an install failure replaces the message: a failed later check keeps offering
  // the version already found (Settings shows check errors).
  const error = installError;
  return (
    <Notice
      tone="primary"
      className="rise mx-3 mb-1.5"
      icon={<Icon.Download />}
      action={
        <>
          {status.install === "in_app" ? (
            <Button size="sm" variant="primary" busy={installing} disabled={installing} onClick={install}>
              {installing
                ? pct !== null
                  ? t("settings.updates.downloading", { percent: pct })
                  : t("settings.updates.installing")
                : t("shell.update.install")}
            </Button>
          ) : (
            <Button size="sm" variant="primary" onClick={() => void openReleasePage(available.version)}>
              {t("shell.update.download")}
            </Button>
          )}
          <IconButton label={t("shell.update.dismiss")} size="xs" onClick={dismiss}>
            <Icon.Close />
          </IconButton>
        </>
      }
    >
      {error ?? t("shell.update.available", { version: available.version })}
    </Notice>
  );
}
