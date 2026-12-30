// @vitest-environment jsdom
import React from "react";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { segmentGraphemes, TwemojiText } from "./twemoji";

describe("TwemojiText", () => {
  it("renders bundled emoji sequences from local assets and preserves Unicode text", () => {
    const message = "Family 👩‍👩‍👧‍👦, heart ❤️, flag 🇺🇸";
    const { container } = render(<TwemojiText text={message} />);

    expect(
      screen
        .getByRole("img", { name: "👩‍👩‍👧‍👦" })
        .querySelector("img")
        ?.getAttribute("src"),
    ).toBe("/twemoji/svg/1f469-200d-1f469-200d-1f467-200d-1f466.svg");
    expect(
      container.querySelector('[aria-label="❤️"] img')?.getAttribute("src"),
    ).toBe("/twemoji/svg/2764.svg");
    expect(
      container.querySelector('[aria-label="🇺🇸"] img')?.getAttribute("src"),
    ).toBe("/twemoji/svg/1f1fa-1f1f8.svg");
    expect(container.textContent).toBe(message);
  });

  it("segments emoji sequences when Intl.Segmenter is unavailable", () => {
    expect(segmentGraphemes("👩‍👩‍👧‍👦❤️🇺🇸", null)).toEqual(["👩‍👩‍👧‍👦", "❤️", "🇺🇸"]);
  });
});
