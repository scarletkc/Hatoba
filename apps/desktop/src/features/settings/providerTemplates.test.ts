import { describe, expect, it } from "vitest";
import { normalizeBaseUrl, parseBaseUrl } from "./aiLogic";
import { PROVIDER_TEMPLATES } from "./providerTemplates";

const title = (x: (typeof PROVIDER_TEMPLATES)[number]) => [x.label, x.site].filter(Boolean).join(" ");

describe("provider templates", () => {
  it("can be told apart in the menu, and each fills in its own address", () => {
    expect(new Set(PROVIDER_TEMPLATES.map(title)).size).toBe(PROVIDER_TEMPLATES.length);
    expect(new Set(PROVIDER_TEMPLATES.map((x) => x.baseUrl)).size).toBe(PROVIDER_TEMPLATES.length);
  });

  it("name the site exactly where a vendor has more than one", () => {
    for (const x of PROVIDER_TEMPLATES) {
      const sites = PROVIDER_TEMPLATES.filter((y) => y.label === x.label).length;
      expect(!!x.site, title(x)).toBe(sites > 1);
    }
  });

  it("fill in an address as the form saves it", () => {
    for (const x of PROVIDER_TEMPLATES) {
      expect(parseBaseUrl(x.baseUrl), title(x)).not.toBeNull();
      expect(normalizeBaseUrl(x.baseUrl), title(x)).toBe(x.baseUrl);
    }
  });

  it("send a key only over HTTPS, and need none for a local server", () => {
    for (const x of PROVIDER_TEMPLATES) {
      const url = new URL(x.baseUrl);
      if (x.group === "local") {
        expect(url.hostname, title(x)).toBe("localhost");
        expect(x.keyUrl, title(x)).toBeUndefined();
      } else {
        expect(url.protocol, title(x)).toBe("https:");
        expect(new URL(x.keyUrl ?? "").protocol, title(x)).toBe("https:");
      }
    }
  });
});
