import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { mockAdapter } from "./api/mock";
import { AppRouter } from "./router";

describe("SPA routes", () => {
  it.each([
    "Home",
    "Chats",
    "Rooms",
    "Directory",
    "Files",
    "Tunnels",
    "Settings",
    "Profile",
  ])("renders %s route", async (name) => {
    const path = `/${name.toLowerCase()}`;
    render(
      <MemoryRouter initialEntries={[path]}>
        <AppRouter adapter={mockAdapter} />
      </MemoryRouter>,
    );
    expect(await screen.findByRole("heading", { name })).toBeTruthy();
  });
});
