import { describe, expect, it } from "vitest";
import { cn } from "./utils";

describe("cn", () => {
  it("combines conditional classes and resolves conflicting Tailwind utilities", () => {
    expect(cn("px-2", { hidden: false }, "px-4", ["text-sm"])).toBe(
      "px-4 text-sm",
    );
  });
});
