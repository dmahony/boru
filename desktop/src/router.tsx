import { Link, Navigate, Route, Routes, useLocation } from "react-router-dom";
import { api } from "./api";
import type { ApiAdapter } from "./api/adapter";

const sections = [
  "home",
  "chats",
  "rooms",
  "directory",
  "files",
  "tunnels",
  "settings",
  "profile",
] as const;
type Section = (typeof sections)[number];
const titles: Record<Section, string> = {
  home: "Home",
  chats: "Chats",
  rooms: "Rooms",
  directory: "Directory",
  files: "Files",
  tunnels: "Tunnels",
  settings: "Settings",
  profile: "Profile",
};

function SectionPage({
  section,
  adapter,
}: {
  section: Section;
  adapter: ApiAdapter;
}) {
  const [items, setItems] = React.useState<unknown[]>([]);
  React.useEffect(() => {
    const load = {
      chats: adapter.listChats,
      rooms: adapter.listRooms,
      directory: adapter.listDirectory,
      files: adapter.listFiles,
      tunnels: adapter.listTunnels,
      profile: adapter.getProfile,
    }[
      section as
        | "chats"
        | "rooms"
        | "directory"
        | "files"
        | "tunnels"
        | "profile"
    ];
    if (load)
      void Promise.resolve(load()).then((data) =>
        setItems(Array.isArray(data) ? data : [data]),
      );
  }, [section, adapter]);
  return (
    <section className="route-page">
      <h1>{titles[section]}</h1>
      {section === "home" ? (
        <p>Peer-to-peer chat, without a central server.</p>
      ) : null}
      {section === "settings" ? (
        <p>Choose your appearance and preferences.</p>
      ) : null}
      <ul>
        {items.map((item, index) => (
          <li key={index}>{JSON.stringify(item)}</li>
        ))}
      </ul>
    </section>
  );
}
import React from "react";

export function AppRouter({ adapter = api }: { adapter?: ApiAdapter } = {}) {
  const location = useLocation();
  const preview =
    import.meta.env.DEV &&
    new URLSearchParams(location.search).get("adapter") === "mock";
  return (
    <div className="app-shell">
      <aside className="app-sidebar">
        <Link className="wordmark" to="/home">
          BORU
        </Link>
        <nav aria-label="Main navigation">
          {sections.map((section) => (
            <Link key={section} to={`/${section}`}>
              {titles[section]}
            </Link>
          ))}
        </nav>
        {preview ? (
          <small className="preview-badge">Design preview · mock data</small>
        ) : null}
      </aside>
      <main className="app-content">
        <Routes>
          {sections.map((section) => (
            <Route
              key={section}
              path={`/${section}`}
              element={<SectionPage section={section} adapter={adapter} />}
            />
          ))}
          <Route path="/" element={<Navigate to="/home" replace />} />
          <Route path="*" element={<Navigate to="/home" replace />} />
          {import.meta.env.DEV ? (
            <Route
              path="/__preview"
              element={<Navigate to="/home?adapter=mock" replace />}
            />
          ) : null}
        </Routes>
      </main>
    </div>
  );
}
