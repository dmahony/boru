import * as React from "react";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import * as TabsPrimitive from "@radix-ui/react-tabs";
import * as DropdownPrimitive from "@radix-ui/react-dropdown-menu";
import * as TooltipPrimitive from "@radix-ui/react-tooltip";
import * as ScrollAreaPrimitive from "@radix-ui/react-scroll-area";
import { Toaster } from "sonner";
import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../lib/utils";
import { invoke } from "@tauri-apps/api/core";
import type { TunnelDto } from "../contract";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 rounded-[var(--radius-sm)] border px-4 py-2 text-sm font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        primary:
          "border-transparent bg-[var(--color-accent)] text-[var(--color-canvas)] hover:opacity-90",
        secondary:
          "border-[var(--color-border)] bg-[var(--color-surface)] hover:bg-[var(--color-surface-raised)]",
        destructive: "border-transparent bg-[var(--color-danger)] text-white",
        ghost:
          "border-transparent bg-transparent hover:bg-[var(--color-surface-raised)]",
      },
      size: { default: "min-h-10", sm: "min-h-8 px-3", icon: "size-10 p-2" },
    },
    defaultVariants: { variant: "primary", size: "default" },
  },
);
export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean;
}
export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild, ...props }, ref) => {
    const Comp = asChild ? Slot : "button";
    return (
      <Comp
        ref={ref}
        className={cn(buttonVariants({ variant, size, className }))}
        {...props}
      />
    );
  },
);
Button.displayName = "Button";
export const Input = React.forwardRef<
  HTMLInputElement,
  React.InputHTMLAttributes<HTMLInputElement>
>(({ className, ...props }, ref) => (
  <input
    ref={ref}
    className={cn(
      "min-h-10 w-full rounded-[var(--radius-sm)] border border-[var(--color-border)] bg-[var(--color-surface)] px-3 text-[var(--color-text)] placeholder:text-[var(--color-text-muted)] focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]",
      className,
    )}
    {...props}
  />
));
Input.displayName = "Input";
export const Dialog = DialogPrimitive.Root;
export const DialogTrigger = DialogPrimitive.Trigger;
export function DialogContent({
  className,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Content>) {
  return (
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay className="boru-dialog-overlay" />
      <DialogPrimitive.Content
        role="dialog"
        aria-modal="true"
        className={cn(
          "fixed left-1/2 top-1/2 z-[var(--z-dialog)] w-[min(90vw,32rem)] -translate-x-1/2 -translate-y-1/2 rounded-[var(--radius-lg)] border border-[var(--color-border)] bg-[var(--color-surface)] p-6 text-[var(--color-text)] shadow-[var(--shadow-dialog)] focus:outline-none",
          className,
        )}
        {...props}
      />
    </DialogPrimitive.Portal>
  );
}
export const DialogTitle = DialogPrimitive.Title;
export const DialogDescription = DialogPrimitive.Description;
export const Tabs = TabsPrimitive.Root;
export const TabsList = TabsPrimitive.List;
export const TabsTrigger = TabsPrimitive.Trigger;
export const TabsContent = TabsPrimitive.Content;
export const DropdownMenu = DropdownPrimitive.Root;
export const DropdownMenuTrigger = DropdownPrimitive.Trigger;
export function DropdownMenuContent({ className, sideOffset = 6, ...props }: React.ComponentProps<typeof DropdownPrimitive.Content>) {
  return <DropdownPrimitive.Portal><DropdownPrimitive.Content className={cn("boru-dropdown-content", className)} sideOffset={sideOffset} collisionPadding={8} avoidCollisions {...props} /></DropdownPrimitive.Portal>;
}
export const DropdownMenuItem = DropdownPrimitive.Item;
export const TooltipProvider = TooltipPrimitive.Provider;
export const Tooltip = TooltipPrimitive.Root;
export const TooltipTrigger = TooltipPrimitive.Trigger;
export const TooltipContent = TooltipPrimitive.Content;
export const ScrollArea = ScrollAreaPrimitive.Root;
export const ScrollBar = ScrollAreaPrimitive.Scrollbar;
export { Toaster };

/** Live view of locally established tunnels. The listing IPC is authoritative. */
export function TunnelManager() {
  const [tunnels, setTunnels] = React.useState<TunnelDto[]>([]);
  const [loading, setLoading] = React.useState(true);
  const [error, setError] = React.useState<string | null>(null);
  const [revoking, setRevoking] = React.useState<string | null>(null);

  const refresh = React.useCallback(async () => {
    setLoading(true);
    try {
      setTunnels(await invoke<TunnelDto[]>("tunnel_list"));
      setError(null);
    } catch (cause) {
      setError(tunnelMessage(cause));
    } finally {
      setLoading(false);
    }
  }, []);
  React.useEffect(() => { void refresh(); }, [refresh]);

  async function revoke(tunnel: TunnelDto) {
    setRevoking(tunnel.id);
    setError(null);
    try {
      await invoke("revoke_tunnel", { tunnelId: tunnel.id });
      setTunnels(current => current.map(item => item.id === tunnel.id ? { ...item, status: "revoked" } : item));
      // Reconcile with the service without forcing navigation or a page reload.
      void refresh();
    } catch (cause) {
      setError(tunnelMessage(cause));
    } finally {
      setRevoking(null);
    }
  }

  return <section aria-label="Tunnel connections" className="settings-panel">
    <div className="settings-panel-heading"><div><h2>Tunnel connections</h2><p>Review and revoke access to shared local services.</p></div>
      <Button type="button" variant="secondary" onClick={() => void refresh()} disabled={loading} aria-label="Refresh tunnel list">Refresh</Button>
    </div>
    {loading && <p role="status">Loading tunnel connections…</p>}
    {error && <p role="alert">{error}</p>}
    {!loading && !error && tunnels.length === 0 && <p>No tunnel connections yet.</p>}
    <ul className="tunnel-list">{tunnels.map(tunnel => <li key={tunnel.id} className="settings-row">
      <div className="tunnel-summary"><strong>{tunnel.allowedPeer}</strong><span>Shared service: {tunnel.target}</span><span>State: {tunnel.status}</span></div>
      {tunnel.status !== "revoked" && <Button type="button" variant="destructive" disabled={revoking !== null} onClick={() => void revoke(tunnel)} aria-label={`Revoke tunnel for ${tunnel.allowedPeer}`}>{revoking === tunnel.id ? "Revoking…" : "Revoke"}</Button>}
      {tunnel.status === "connected" && <dl className="tunnel-details"><dt>Local endpoint</dt><dd>{tunnel.target}</dd><dt>Peer</dt><dd>{tunnel.allowedPeer}</dd><dt>Active connections</dt><dd>{tunnel.activeConnections}</dd><dt>State</dt><dd>{tunnel.status}</dd></dl>}
    </li>)}</ul>
  </section>;
}

function tunnelMessage(cause: unknown): string {
  const message = String(cause);
  if (message.includes("untrusted") || message.includes("not_trusted")) return "This peer is not trusted. Review peer trust before establishing a tunnel.";
  if (message.includes("no_identity")) return "Select an identity to view tunnel connections.";
  return `Tunnel operation failed: ${message}`;
}
