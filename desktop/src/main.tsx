import React from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { AppRouter } from "./router";
import "./style.css";

type Theme = "light" | "dark" | "amoled";
const themes: { id: Theme; label: string }[] = [
  { id: "light", label: "Light" },
  { id: "dark", label: "Dark" },
  { id: "amoled", label: "AMOLED" },
];
function ThemeControl() {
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
  return (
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
  );
}

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <BrowserRouter>
      <AppRouter />
      <ThemeControl />
    </BrowserRouter>
  </React.StrictMode>,
);
