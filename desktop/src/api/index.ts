/// <reference types="vite/client" />
import { mockAdapter } from "./mock";
import { tauriAdapter } from "./tauri";

// Deliberately compile-time gated: production builds can never select fixtures.
export const api =
  import.meta.env.DEV &&
  new URLSearchParams(location.search).get("adapter") === "mock"
    ? mockAdapter
    : tauriAdapter;
