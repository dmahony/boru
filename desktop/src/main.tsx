import React from "react";
import { createRoot } from "react-dom/client";
import "./style.css";

const ComponentGallery = import.meta.env.DEV
  ? React.lazy(() =>
      import("./gallery").then(({ ComponentGallery }) => ({
        default: ComponentGallery,
      })),
    )
  : null;

type Theme = "light" | "dark" | "amoled";
const themes: { id: Theme; label: string }[] = [
  { id: "light", label: "Light" },
  { id: "dark", label: "Dark" },
  { id: "amoled", label: "AMOLED" },
];
export function App() {
  const [theme, setTheme] = React.useState<Theme>(() => {
    const saved = localStorage.getItem("boru-theme");
    return themes.some((item) => item.id === saved)
      ? (saved as Theme)
      : "light";
  });
  React.useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("boru-theme", theme);
  }, [theme]);
  const gallery =
    import.meta.env.DEV &&
    new URLSearchParams(location.search).get("gallery") === "1";
  return gallery && ComponentGallery ? (
    <React.Suspense fallback={null}>
      <ComponentGallery />
    </React.Suspense>
  ) : (
    <main className="app-shell">
      <section className="welcome" aria-labelledby="brand">
        <h1 className="wordmark" id="brand">
          BORU
        </h1>
        <p>Peer-to-peer chat, without a central server.</p>
        <div className="theme-picker" role="group" aria-label="Color theme">
          {themes.map(({ id, label }) => (
            <button
              key={id}
              type="button"
              aria-pressed={theme === id}
              onClick={() => setTheme(id)}
            >
              {label}
            </button>
          ))}
        </div>
      </section>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
