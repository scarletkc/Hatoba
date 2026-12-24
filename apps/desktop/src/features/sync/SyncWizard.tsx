import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { api, toAppError } from "@/ipc/api";
import type { DeployTarget, SyncConfigInput } from "@/ipc/types";
import { D1Step } from "./D1Step";
import { DeployStep } from "./DeployStep";
import { MethodStep } from "./MethodStep";
import { PasswordStep } from "./PasswordStep";
import { EMPTY_D1, EMPTY_DEPLOY, EMPTY_WORKER, type D1Form, type Method, type WorkerForm } from "./wizardTypes";
import { WorkerStep } from "./WorkerStep";

/** `join` means it already holds a vault, which this device joins. */
type Remote =
  | { kind: "config"; config: SyncConfigInput; join: boolean }
  | { kind: "deployed"; handle: string }
  | { kind: "existing"; handle: string; target: DeployTarget };

export function SyncWizard() {
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [method, setMethod] = useState<Method>("deploy");
  const [worker, setWorker] = useState<WorkerForm>(EMPTY_WORKER);
  const [server, setServer] = useState<WorkerForm>(EMPTY_WORKER);
  const [d1, setD1] = useState<D1Form>(EMPTY_D1);
  const [deploy, setDeploy] = useState(EMPTY_DEPLOY);
  const [remote, setRemote] = useState<Remote | null>(null);

  // A deployment's tokens live in Rust until the wizard goes away.
  const handle = useRef<string | null>(null);
  handle.current = deploy.start?.handle ?? null;
  useEffect(
    () => () => {
      if (handle.current) void api.deploy_cancel(handle.current);
    },
    [],
  );

  const patch =
    <F,>(set: Dispatch<SetStateAction<F>>) =>
    (p: Partial<F>) =>
      set((f) => ({ ...f, ...p }));

  if (step === 3 && remote) {
    const submit = (() => {
      switch (remote.kind) {
        case "config":
          return async (pw: string) => {
            try {
              await (remote.join ? api.sync_join(remote.config, pw) : api.sync_configure(remote.config, pw));
            } catch (e) {
              // Only the setup itself checks the token, whose field is a step back.
              if (toAppError(e).code === "setup_token") {
                patch(method === "server" ? setServer : setWorker)({ tokenRejected: true });
                setStep(2);
              }
              throw e;
            }
          };
        case "deployed":
          return (pw: string) => api.deploy_setup(remote.handle, pw);
        case "existing":
          return async (pw: string) => {
            try {
              await api.deploy_join(remote.handle, remote.target, pw);
            } catch (e) {
              // Joining looks the Worker up again. The way to a new sign-in is at the check of
              // the review, which a kept plan would skip.
              if (toAppError(e).code === "cloudflare_signed_out") {
                setDeploy((f) => ({ ...f, plan: null, planError: toAppError(e) }));
                setStep(2);
              }
              throw e;
            }
          };
      }
    })();
    const join = remote.kind === "existing" || (remote.kind === "config" && remote.join);
    return <PasswordStep submit={submit} join={join} onBack={() => setStep(2)} />;
  }
  if (step === 2) {
    const next = (config: SyncConfigInput, join: boolean) => {
      setRemote({ kind: "config", config, join });
      setStep(3);
    };
    if (method === "d1") return <D1Step form={d1} update={patch(setD1)} onBack={() => setStep(1)} onNext={next} />;
    if (method === "deploy")
      return (
        <DeployStep
          form={deploy}
          set={setDeploy}
          onBack={() => setStep(1)}
          onReady={(h) => {
            setRemote({ kind: "deployed", handle: h });
            setStep(3);
          }}
          onJoin={(h, target) => {
            setRemote({ kind: "existing", handle: h, target });
            setStep(3);
          }}
        />
      );
    if (method === "server")
      return <WorkerStep server form={server} update={patch(setServer)} onBack={() => setStep(1)} onNext={next} />;
    return <WorkerStep form={worker} update={patch(setWorker)} onBack={() => setStep(1)} onNext={next} />;
  }
  return <MethodStep method={method} onChange={setMethod} onNext={() => setStep(2)} />;
}
