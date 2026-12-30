import { Fragment } from "react";
import { twemojiAssetKeys } from "./twemoji-assets";

const segmenter =
  typeof Intl.Segmenter === "undefined"
    ? null
    : new Intl.Segmenter(undefined, { granularity: "grapheme" });

function isRegionalIndicator(codepoint: number): boolean {
  return codepoint >= 0x1f1e6 && codepoint <= 0x1f1ff;
}

function isGraphemeExtender(codepoint: number): boolean {
  return (
    (codepoint >= 0x0300 && codepoint <= 0x036f) ||
    (codepoint >= 0x1ab0 && codepoint <= 0x1aff) ||
    (codepoint >= 0x1dc0 && codepoint <= 0x1dff) ||
    (codepoint >= 0x20d0 && codepoint <= 0x20ff) ||
    (codepoint >= 0xfe00 && codepoint <= 0xfe0f) ||
    (codepoint >= 0xfe20 && codepoint <= 0xfe2f) ||
    (codepoint >= 0x1f3fb && codepoint <= 0x1f3ff) ||
    (codepoint >= 0xe0020 && codepoint <= 0xe007f) ||
    (codepoint >= 0xe0100 && codepoint <= 0xe01ef)
  );
}

export function segmentGraphemes(
  text: string,
  preferredSegmenter = segmenter,
): string[] {
  if (preferredSegmenter)
    return Array.from(preferredSegmenter.segment(text), (item) => item.segment);

  const clusters: string[] = [];
  for (const character of Array.from(text)) {
    const codepoint = character.codePointAt(0)!;
    const previous = clusters[clusters.length - 1];
    const previousPoints = previous ? Array.from(previous) : [];
    const previousCodepoint =
      previousPoints[previousPoints.length - 1]?.codePointAt(0);
    const joinsRegionalPair =
      isRegionalIndicator(codepoint) &&
      previousPoints.length === 1 &&
      isRegionalIndicator(previousPoints[0].codePointAt(0)!);

    if (
      previous &&
      (codepoint === 0x200d ||
        previousCodepoint === 0x200d ||
        isGraphemeExtender(codepoint) ||
        joinsRegionalPair)
    ) {
      clusters[clusters.length - 1] += character;
    } else {
      clusters.push(character);
    }
  }
  return clusters;
}

function assetKeyFor(emoji: string): string | null {
  const codepoints = Array.from(emoji, (character) =>
    character.codePointAt(0)!.toString(16),
  );
  const candidates = [
    codepoints.join("-"),
    codepoints.filter((codepoint) => codepoint !== "fe0f").join("-"),
  ];
  return (
    candidates.find((candidate) => twemojiAssetKeys.has(candidate)) ?? null
  );
}

export function TwemojiText({ text }: { text: string }) {
  return (
    <>
      {segmentGraphemes(text).map((segment, index) => {
        const key = assetKeyFor(segment);
        return key ? (
          <span
            key={`${index}-${key}`}
            className="twemoji"
            role="img"
            aria-label={segment}
          >
            <img src={`/twemoji/svg/${key}.svg`} alt="" draggable={false} />
            <span className="twemoji-source" aria-hidden="true">
              {segment}
            </span>
          </span>
        ) : (
          <Fragment key={index}>{segment}</Fragment>
        );
      })}
    </>
  );
}
