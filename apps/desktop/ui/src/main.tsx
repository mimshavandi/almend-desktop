import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./components/App";
import { SetupGate } from "./components/GettingReady";
import { StartGate } from "./components/StartGate";
import { api, type Api } from "./ipc/commands";
import { applyAppearance, readAppearance } from "./appearance";
import "./styles.css";

async function pickApi(): Promise<Api> {
  const inTauri = "__TAURI_INTERNALS__" in window;
  if (!inTauri && import.meta.env.DEV) {
    // `npm run dev` in a plain browser: talk to an in-memory mock instead of Rust.
    const { createMockApi } = await import("./ipc/mock");
    return createMockApi();
  }
  return api;
}

const root = document.getElementById("root");
if (root === null) throw new Error("missing #root");
applyAppearance(readAppearance());
const theme = new URLSearchParams(window.location.search).get("theme");
if (import.meta.env.DEV && (theme === "light" || theme === "dark")) {
  document.documentElement.dataset["theme"] = theme;
}
void pickApi().then((chosen) => {
  createRoot(root).render(
    <StrictMode>
      <StartGate api={chosen}>
        {(notice, offerRecovery) => (
          // First launch: the search model is downloaded before the app opens (#1667).
          <SetupGate api={chosen}>
            <App
              api={chosen}
              startNotice={notice}
              offerRecovery={offerRecovery}
            />
          </SetupGate>
        )}
      </StartGate>
    </StrictMode>,
  );
});
