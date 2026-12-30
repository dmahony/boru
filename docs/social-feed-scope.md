# Social feed scope (BRT-046)

## Repository feature detection

The repository has a `UserProfile` model and profile UI/API support. It also has a Home **Recent Activity** panel, controlled by `HomeTheme::show_activity_feed`; that panel is a presentation of existing local activity and peer events, not user-authored posts.

No user-post/newsfeed model, social-feed service, feed storage, or feed-specific network protocol was found in the current source. Therefore the migration does not add a social-feed screen, storage, or protocol. Profile support remains independent from the optional Recent Activity presentation setting.

## Empty-state and feature-gating contract

- If no real social-feed service/model is available, no social-feed navigation, composer, or empty-state feed screen is exposed. This is the intentional empty state: the feature is absent, rather than showing a fabricated feed.
- Existing Home Recent Activity visibility continues to follow `HomeTheme::show_activity_feed`; it must not be interpreted as enabling social posts.
- A future social-feed feature must have an explicit feature flag separate from profile support and may render only when backed by a real service.

## Regression evidence

- Feature detection: source audit found `UserProfile` and Recent Activity UI, but no user-post/feed types or service; no feed-specific protocol/storage was introduced.
- Empty state: with no feed service present, the migration contributes no user-facing feed/composer/empty-feed route. Existing activity panel behavior is unchanged.
- Scope follow-up: the separately estimated planning epic is tracked as `t_242b5d23`.
