import { useT } from "../i18n";
import type { ConfigPayload } from "../types";
import { Notice } from "./ui";

/** What is wrong with the config file: unreadable at start, or the last change not saved. */
export function ConfigNotices({ config, className }: { config: ConfigPayload; className: string }) {
  const { t } = useT();
  const { unread, error } = config;
  return (
    <>
      {unread && (
        <Notice tone="warning" className={className}>
          {unread.kept_at
            ? t("shell.notice.configKept", { path: unread.kept_at, error: unread.error })
            : t("shell.notice.configUnread", { error: unread.error })}
        </Notice>
      )}
      {error && <Notice tone="warning" className={className}>{t("shell.notice.configNotSaved", { error })}</Notice>}
    </>
  );
}
