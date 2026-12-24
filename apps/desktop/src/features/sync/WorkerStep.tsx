import { Fragment, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Button, DisclosureCaret, Icon, LinkButton, StatusLine, TextField, WordBreaks, isImeEvent } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { Field } from "@/features/keys/Field";
import { useT, type MessageKey } from "@/i18n";
import { api } from "@/ipc/api";
import type { SyncConfigInput } from "@/ipc/types";
import { DEPLOY_GUIDE_URL, DEPLOY_URL, SELF_HOST_GUIDE_URL, openExternal } from "@/lib/external";
import { cx } from "@/lib/cx";
import { checkSyncUrl } from "@/lib/syncUrl";
import type { WorkerForm } from "./wizardTypes";
import { BackContinue, WizardFrame, WizardTitle } from "./WizardFrame";
import s from "./Wizard.module.css";

/** A copy of the manual steps in `workers/sync/README.md`, in its order: the two change together. */
const WRANGLER_STEPS = [
  "npm install",
  "npx wrangler d1 create hatoba",
  "npx wrangler d1 migrations apply hatoba --remote",
  "npx wrangler secret put SETUP_TOKEN",
  "npx wrangler deploy",
];

/** A copy of the `docker run` command in `workers/sync/README.md`: the two change together. */
const DOCKER_RUN =
  "docker run -d --name hatoba-sync --restart unless-stopped -p 8080:8080 -v hatoba-sync:/data -e SETUP_TOKEN=<token> ghcr.io/scarletkc/hatoba-sync";

/** `server` is a self-hosted sync server, which speaks the Worker's API. */
export function WorkerStep({
  server = false,
  form,
  update,
  onBack,
  onNext,
}: {
  server?: boolean;
  form: WorkerForm;
  update: (patch: Partial<WorkerForm>) => void;
  onBack: () => void;
  onNext: (config: SyncConfigInput, join: boolean) => void;
}) {
  const t = useT();
  const urlId = useId();
  const tokenId = useId();
  const { test } = form;
  const [urlProblem, setUrlProblem] = useState<MessageKey | null>(null);
  const ok = test.status === "ok" ? test.result : null;
  const initialized = !!ok?.initialized;
  const canTest = form.url.trim().length > 0 && test.status !== "testing";
  const canContinue = !!ok && (initialized || form.token.trim().length > 0);

  // Only the answer for the URL in the field counts: whether it holds a vault decides the flow.
  // Editing the URL, a new test and leaving the step all end the one in flight; the wizard keeps
  // `form`, so a late answer would otherwise land in the next visit. A test still shown as running
  // when the step comes back is one of those, so it can be run again.
  const request = useRef(0);
  useEffect(() => {
    if (test.status === "testing") update({ test: { status: "idle" } });
    const current = request;
    return () => {
      current.current++;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const runTest = async () => {
    if (!canTest) return;
    const checked = checkSyncUrl(form.url, server);
    if ("problem" in checked) return setUrlProblem(checked.problem);
    const n = ++request.current;
    const { url } = checked;
    update({ url, test: { status: "testing" } });
    try {
      const result = await api.sync_test({ kind: "worker", url, setup_token: form.token.trim() || null });
      if (n !== request.current) return;
      update({
        test: result.ok
          ? { status: "ok", result }
          : { status: "failed", message: result.error ? errorMessage(t, result.error) : t("sync.test.failed") },
      });
    } catch (e) {
      if (n === request.current) update({ test: { status: "failed", message: errorMessage(t, e) } });
    }
  };

  const status = (() => {
    if (test.status === "ok") {
      const parts = [t(initialized ? "sync.test.hasVault" : "sync.test.connected")];
      if (test.result.version)
        parts.push(t(server ? "sync.test.serverVersion" : "sync.test.version", { version: test.result.version }));
      if (test.result.latency_ms !== null) parts.push(`${test.result.latency_ms} ms`);
      return { tone: "success" as const, text: parts.join(" · ") };
    }
    if (test.status === "failed") return { tone: "error" as const, text: test.message };
    return null;
  })();

  return (
    <WizardFrame
      step={2}
      footer={
        <BackContinue
          disabled={!canContinue}
          onBack={onBack}
          onContinue={() =>
            ok &&
            onNext(
              // The test that passed left the checked address in the form.
              { kind: "worker", url: form.url, setup_token: initialized ? null : form.token.trim() },
              initialized,
            )
          }
        />
      }
    >
      {server ? <ServerSetup /> : <WorkerSetup />}

      <div className={s.fields}>
        <Field
          label={t(server ? "sync.serverUrl" : "sync.workerUrl")}
          htmlFor={urlId}
          error={urlProblem && t(urlProblem)}
        >
          <TextField
            id={urlId}
            mono
            large
            value={form.url}
            placeholder={t(server ? "sync.serverUrl.placeholder" : "sync.workerUrl.placeholder")}
            inputMode="url"
            invalid={!!urlProblem || test.status === "failed"}
            trailing={ok ? <Icon name="check-circle" fill size={16} color="var(--green)" /> : undefined}
            onChange={(e) => {
              request.current++;
              setUrlProblem(null);
              update({ url: e.target.value, tokenRejected: false, test: { status: "idle" } });
            }}
            onKeyDown={(e) => e.key === "Enter" && !isImeEvent(e) && void runTest()}
          />
        </Field>
        <Field
          label={t("sync.setupToken")}
          htmlFor={tokenId}
          hint={t(server ? "sync.server.setupToken.hint" : "sync.setupToken.hint")}
          error={form.tokenRejected && t("err.setup_token")}
        >
          <TextField
            id={tokenId}
            large
            secret
            value={form.token}
            invalid={form.tokenRejected}
            autoFocus={form.tokenRejected}
            onChange={(e) => update({ token: e.target.value, tokenRejected: false })}
            onKeyDown={(e) => e.key === "Enter" && !isImeEvent(e) && void runTest()}
          />
        </Field>
        <div className={s.testRow}>
          <Button
            size="sm"
            icon="plugs-connected"
            busy={test.status === "testing"}
            disabled={!canTest}
            onClick={() => void runTest()}
          >
            {t("sync.test")}
          </Button>
          {status && (
            <div className={s.testStatus} role="status">
              <StatusLine tone={status.tone}>{status.text}</StatusLine>
            </div>
          )}
        </div>
      </div>
    </WizardFrame>
  );
}

function WorkerSetup() {
  const t = useT();
  const [wranglerOpen, setWranglerOpen] = useState(true);
  return (
    <>
      <WizardTitle title={t("sync.w2.title")} body={t("sync.w2.body")} />

      <div className={s.oneClick}>
        <Icon name="cloud" className={s.oneClickIcon} />
        <div className={s.oneClickText}>
          <div className={s.oneClickTitle}>{t("sync.oneClick")}</div>
          <div className={s.oneClickDesc}>{t("sync.oneClick.desc")}</div>
        </div>
        <Button trailingIcon="arrow-up-right" onClick={() => void openExternal(DEPLOY_URL)}>
          {t("sync.deploy")}
        </Button>
      </div>

      <div className={s.commands}>
        <button
          type="button"
          className={s.disclosure}
          aria-expanded={wranglerOpen}
          onClick={() => setWranglerOpen((v) => !v)}
        >
          <DisclosureCaret open={wranglerOpen} />
          {t("sync.wrangler")}
        </button>
        {wranglerOpen && (
          <>
            <div className={s.cwd}>
              <WordBreaks>{t("sync.wrangler.cwd")}</WordBreaks>
            </div>
            <Commands lines={WRANGLER_STEPS} />
            <GuideLink url={DEPLOY_GUIDE_URL}>{t("sync.wrangler.guide")}</GuideLink>
          </>
        )}
      </div>
    </>
  );
}

function ServerSetup() {
  const t = useT();
  return (
    <>
      <WizardTitle title={t("sync.server.title")} body={t("sync.server.body")} />
      <div className={s.commands}>
        <div className={s.cwd}>
          <WordBreaks>{t("sync.server.run")}</WordBreaks>
        </div>
        <Commands lines={[DOCKER_RUN]} />
        <GuideLink url={SELF_HOST_GUIDE_URL}>{t("sync.server.guide")}</GuideLink>
      </div>
    </>
  );
}

/** A line wraps only between arguments, so `hatoba-sync` never reads as two. */
function Commands({ lines }: { lines: string[] }) {
  return (
    <div className={cx(s.code, "selectable")}>
      {lines.map((line) => (
        <div key={line} className={s.codeLine}>
          <span className={s.prompt}>$ </span>
          {line.split(" ").map((arg, i) => (
            <Fragment key={i}>
              {i > 0 && " "}
              <span className={s.codeArg}>{arg}</span>
            </Fragment>
          ))}
        </div>
      ))}
    </div>
  );
}

function GuideLink({ url, children }: { url: string; children: ReactNode }) {
  return (
    <LinkButton className={s.guideLink} onClick={() => void openExternal(url)}>
      <span className={s.externalLink}>
        {children}
        <Icon name="arrow-up-right" />
      </span>
    </LinkButton>
  );
}
