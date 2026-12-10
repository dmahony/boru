# Deterministic message profiling fixture

This is a development-only, in-memory frontend fixture. It never invokes Tauri IPC, writes SQLite/preferences, or mutates the active profile. It is not a substitute for production chat history.

Use only an isolated disposable Boru profile (separate HOME, XDG_DATA_HOME, and XDG_CONFIG_HOME); never opt into this on a real user profile. Serve/build the frontend with `VITE_MESSAGE_PROFILE_FIXTURE=1`, then open the app URL with `?disposable-profile=1`. Both gates are required, and Vite production builds do not expose the panel because `import.meta.env.DEV` is false. Open the fixture route to render 10,000 deterministic messages; select a cycle count and run the open/close workload. The workload closes the route at the end of every cycle.
