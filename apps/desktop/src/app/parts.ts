import { lazyModule } from "@/lib/lazyModule";

/** Everything past the lock screen. Unlocking starts loading its code while the vault opens. */
export const workspace = lazyModule(() =>
  import("./Workspace").then(async (module) => {
    await module.warm();
    return module;
  }),
);

export const onboarding = lazyModule(() => import("@/features/onboarding/Onboarding"));
