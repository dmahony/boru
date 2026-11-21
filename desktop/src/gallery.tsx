import { useState } from "react";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from "./components/ui";

const rooms = [
  { name: "General", unread: 2, active: true },
  { name: "Design", unread: 0, active: false },
  { name: "Release crew", unread: 8, active: false },
];

export function ComponentGallery() {
  const [dialogOpen, setDialogOpen] = useState(false);
  return (
    <main className="gallery" data-testid="component-gallery">
      <header className="gallery-header">
        <div>
          <span className="eyebrow">BORU / DESIGN SYSTEM</span>
          <h1>Component gallery</h1>
          <p>Deterministic previews for shared desktop UI.</p>
        </div>
        <div className="theme-picker" role="group" aria-label="Color theme">
          {(["light", "dark", "amoled"] as const).map((theme) => (
            <button
              key={theme}
              type="button"
              data-testid={`theme-${theme}`}
              onClick={() => {
                document.documentElement.dataset.theme = theme;
                localStorage.setItem("boru-theme", theme);
              }}
            >
              {theme === "amoled"
                ? "AMOLED"
                : theme[0].toUpperCase() + theme.slice(1)}
            </button>
          ))}
        </div>
      </header>
      <section className="gallery-grid">
        <article className="gallery-card" data-story="navigation-items">
          <h2>Navigation items</h2>
          <nav aria-label="Room navigation" className="room-list">
            {rooms.map((room) => (
              <button
                className={`room-item ${room.active ? "is-active" : ""}`}
                key={room.name}
                data-testid={`room-${room.name.toLowerCase().replace(/ /g, "-")}`}
              >
                <span className="room-icon">#</span>
                <span>{room.name}</span>
                {room.unread > 0 && (
                  <span className="unread">{room.unread}</span>
                )}
              </button>
            ))}
          </nav>
        </article>
        <article className="gallery-card messages" data-story="message-bubbles">
          <h2>Message bubbles</h2>
          <div className="bubble-row">
            <div className="avatar">AL</div>
            <div>
              <strong>
                Alice <time>10:32</time>
              </strong>
              <p className="bubble incoming">
                Morning! The new release is looking good.
              </p>
            </div>
          </div>
          <div className="bubble-row outgoing">
            <div>
              <strong>
                You <time>10:33</time>
              </strong>
              <p className="bubble sent">
                Great work — shipping after review.{" "}
                <span className="delivery">✓✓</span>
              </p>
            </div>
          </div>
          <div className="bubble-row">
            <div className="avatar">MK</div>
            <div>
              <strong>
                Mika <time>10:34</time>
              </strong>
              <p className="bubble incoming">
                Attachment ready{" "}
                <span className="file-chip">
                  ↧&nbsp; release-notes.pdf · 1.2 MB
                </span>
              </p>
            </div>
          </div>
        </article>
        <article className="gallery-card" data-story="cards">
          <h2>Cards</h2>
          <div className="project-card">
            <div className="project-icon">✳</div>
            <div>
              <strong>Release planning</strong>
              <p>5 members · Updated just now</p>
            </div>
            <span className="online-dot" aria-label="Active" />
          </div>
          <div className="project-card muted-card">
            <div className="project-icon">◈</div>
            <div>
              <strong>Design feedback</strong>
              <p>3 members · Yesterday</p>
            </div>
          </div>
        </article>
        <article className="gallery-card" data-story="progress">
          <h2>Progress &amp; status</h2>
          <div className="progress-label">
            <span>File transfer</span>
            <span>68%</span>
          </div>
          <div
            className="progress-track"
            role="progressbar"
            aria-label="File transfer"
            aria-valuenow={68}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <span />
          </div>
          <div className="status-row">
            <span className="status-pill success">● Connected</span>
            <span className="status-pill pending">◌ Sending</span>
            <span className="status-pill danger">! Failed</span>
          </div>
        </article>
        <article className="gallery-card" data-story="dialogs">
          <h2>Dialogs</h2>
          <p className="muted">
            Confirmations use accessible, keyboard-friendly dialogs.
          </p>
          <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
            <DialogTrigger asChild>
              <Button data-testid="open-dialog">Open confirmation</Button>
            </DialogTrigger>
            <DialogContent data-testid="confirmation-dialog">
              <DialogTitle>Leave this room?</DialogTitle>
              <DialogDescription>
                You can rejoin this room at any time.
              </DialogDescription>
              <div className="dialog-actions">
                <Button
                  variant="secondary"
                  onClick={() => setDialogOpen(false)}
                >
                  Cancel
                </Button>
                <Button
                  variant="destructive"
                  onClick={() => setDialogOpen(false)}
                >
                  Leave room
                </Button>
              </div>
            </DialogContent>
          </Dialog>
        </article>
        <article className="gallery-card empty-card" data-story="empty-states">
          <div className="empty-icon">☁</div>
          <h2>No shared files yet</h2>
          <p>Files shared in this conversation will appear here.</p>
          <Button variant="secondary">Share a file</Button>
        </article>
      </section>
      <footer className="gallery-footer">
        Dev-only preview · Stable fixtures · <code>data-story</code> selectors
      </footer>
    </main>
  );
}
