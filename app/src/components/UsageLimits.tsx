import { useState } from "react";
import { t, useT } from "../i18n";
import { patchSettings, refreshClaudeLimits, refreshVendorLimits } from "../lib/ipc";
import {
  BarMenu,
  CardMenu,
  HiddenBars,
  HiddenDrawer,
  HideWindowButton,
  SortableCards,
  limitKey,
  useBarLayout,
  useLimitsLayout,
} from "./LimitsOrder";
import { LimitGauge } from "./LimitGauge";
import { ClaudeSignIn, GeminiConnect } from "./LimitsPanel";
import { Icon } from "./icons";
import { Segmented, VendorDot, type SegmentOption } from "./ui";
import { agentId, type AppSettings, type LimitStyle, type UsageLimits as Limits } from "../types";

function limitStyles(): readonly SegmentOption<LimitStyle>[] {
  return [
    { value: "ring", label: <Icon.LimitRing />, title: t("usage.style.rings") },
    { value: "bar", label: <Icon.LimitBar />, title: t("usage.style.bars") },
    { value: "number", label: <Icon.LimitNumber />, title: t("usage.style.numbers") },
  ];
}

/**
 * The Usage page's Limits rail: one block per tool in a single column beside the main
 * column (under it in a narrow window), which the user can reorder (drag or Move earlier
 * / later), hide, and show again, drawn as rings, bars, or figures. Per-window hiding,
 * tools without usage, sign-in and Connect guides all stay. Rows come from Rust
 * (`usage_view`), already in the user's order.
 */
export function UsageLimits({ limits, settings }: { limits: Limits[]; settings: AppSettings }) {
  const { t } = useT();
  const layout = useLimitsLayout(limits, settings);
  const [styleError, setStyleError] = useState<string | null>(null);
  if (limits.length === 0) return null;
  const style = settings.usage_limit_style;
  const setStyle = (next: LimitStyle) => {
    setStyleError(null);
    patchSettings({ usage_limit_style: next }).catch((e: unknown) => setStyleError(String(e)));
  };
  return (
    <section aria-label={t("usage.limits.title")} className="card-flat min-w-0 p-4">
      <div className="mb-2 flex items-center gap-2">
        <h2 className="min-w-0 flex-1 truncate text-title font-strong tracking-[-0.01em] text-foreground">{t("usage.limits.title")}</h2>
        <Segmented size="sm" label={t("usage.style.label")} value={style} options={limitStyles()} onChange={setStyle} />
      </div>
      <p className="mb-1 text-fine text-muted-foreground">{t("usage.page.agents.limitsNote")}</p>
      <SortableCards
        className="flex flex-col [&>*+*>section]:border-t [&>*+*>section]:border-border"
        items={layout.shown.map((l) => ({
          key: limitKey(l),
          node: <LimitsCard limits={l} style={style} />,
        }))}
        onReorder={layout.reorder}
        onHide={layout.hide}
      />
      <HiddenDrawer hidden={layout.hidden} onShow={layout.show} />
      {(layout.error ?? styleError) && <p className="pt-1 text-fine text-destructive-ink">{layout.error ?? styleError}</p>}
    </section>
  );
}

function LimitsCard({ limits, style }: { limits: Limits; style: LimitStyle }) {
  const agent = agentId(limits.agent);
  const bars = useBarLayout(limits);
  const asBars = style === "bar";
  return (
    <section className="py-3">
      {/* A long "As of" date wraps under the title rather than squeezing it. */}
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
        <span className="flex min-w-0 items-center gap-2">
          <VendorDot agent={agent} />
          <span className="text-ui font-medium text-foreground">{limits.title}</span>
        </span>
        <span className="ml-auto whitespace-nowrap text-fine text-muted-foreground">{limits.as_of}</span>
        <CardMenu title={limits.title} />
      </div>
      {limits.missing && <p className="mt-1 text-meta text-muted-foreground">{limits.missing}</p>}
      {limits.windows.length > 0 &&
        (asBars ? (
          <SortableCards
            level="bar"
            className="mt-2.5 flex flex-col gap-3"
            items={limits.windows.map((w) => ({
              key: w.key,
              node: (
                <LimitGauge
                  tool={limits.title}
                  window={w}
                  style="bar"
                  actions={<BarMenu title={w.label} />}
                />
              ),
            }))}
            onReorder={bars.reorder}
            onHide={bars.hide}
          />
        ) : (
          <div className="mt-2.5 flex flex-wrap gap-x-4 gap-y-3">
            {limits.windows.map((w) => (
              <LimitGauge
                key={w.key}
                tool={limits.title}
                window={w}
                style={style}
                actions={<HideWindowButton title={w.label} onHide={() => bars.hide(w.key)} />}
              />
            ))}
          </div>
        ))}
      {bars.hidden.length > 0 && (
        <div className="mt-2">
          <HiddenBars hidden={bars.hidden} onShow={bars.show} />
        </div>
      )}
      {bars.error && <p className="mt-1 text-fine text-destructive-ink">{bars.error}</p>}
      {limits.stale && <p className="mt-2 text-fine text-muted-foreground">{limits.stale}</p>}
      {limits.gemini_setup && (
        <div className="mt-2">
          <GeminiConnect setup={limits.gemini_setup} onCheck={() => void refreshVendorLimits("gemini-cli").catch(() => undefined)} />
        </div>
      )}
      {limits.fetch?.setup && (
        <div className="mt-2">
          <ClaudeSignIn setup={limits.fetch.setup} onCheck={() => void refreshClaudeLimits().catch(() => undefined)} />
        </div>
      )}
    </section>
  );
}
