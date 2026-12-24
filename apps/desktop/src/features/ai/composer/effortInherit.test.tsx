import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiProviderView, AiSettingsView } from "@/ipc/types";

vi.mock("@/ipc/api", async (importActual) => ({ ...(await importActual<typeof import("@/ipc/api")>()), api: {} }));
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { t } = await import("@/i18n");
const { Composer } = await import("./Composer");
const { blankSlot, HOME_SLOT, useAi } = await import("../store");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const provider: AiProviderView = {
  id: "p1",
  name: "Mock",
  protocol: "chat_completions",
  base_url: "http://127.0.0.1/v1",
  has_api_key: false,
  auth_header: "x-api-key",
  models: [
    {
      id: "m1",
      name: "Model 1",
      context_window: null,
      max_output_tokens: null,
      efforts: ["low", "medium", "high"],
      adaptive_thinking: null,
    },
  ],
  chatgpt: null,
  updated_at: 0,
};

const settings: AiSettingsView = {
  default_model: { provider_id: "p1", model_id: "m1" },
  default_effort: "high",
  search_provider_id: null,
  native_search: true,
  builtin_skill_enabled: true,
  custom_instructions: "",
  send_terminal_screen: true,
  memory: true,
  text_size: 13,
  auto_compact_limit: null,
  judge_model: null,
  quick_model: null,
};

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

beforeEach(() => {
  useAi.setState({
    slots: { [HOME_SLOT]: blankSlot("manual") },
    catalog: { providers: [provider], settings, loaded: true },
  });
});

describe("Composer thinking effort inheritance", () => {
  it("inherits default_effort from settings when slot effort is null", () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<Composer slotId={HOME_SLOT} tools={false} />));
    unmount = () => {
      root.unmount();
      host.remove();
    };
    const modelButton = host.querySelector<HTMLButtonElement>(`button[aria-label*="${t("ai.effort")}:"]`);
    expect(modelButton?.getAttribute("aria-label")).toContain(`${t("ai.effort")}: ${t("ai.effort.high")}`);
  });
});
