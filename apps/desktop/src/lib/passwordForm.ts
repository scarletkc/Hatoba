import { useState } from "react";
import { errorMessage } from "@/app/errors";
import { useT } from "@/i18n";

/**
 * A form that sends the master password. `run` gets it and a way to clear it from the field; when `run` throws, its
 * error shows and the form can be sent again, and when it returns the form stays busy, as it is about to go away.
 */
export function usePasswordForm(run: (password: string, clear: () => void) => Promise<void>) {
  const t = useT();
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (!password || busy) return;
    setBusy(true);
    setError(null);
    try {
      await run(password, () => setPassword(""));
    } catch (e) {
      setError(errorMessage(t, e));
      setBusy(false);
    }
  };
  return { password, setPassword, busy, error, setError, submit };
}
