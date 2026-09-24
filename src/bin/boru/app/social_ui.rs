//! Reusable presentation components for the friends-only social surfaces.
//!
//! The service layer owns persistence, authorization, sync and media fetching.
//! This module deliberately accepts an owned snapshot so the same post card can
//! be used by the Home feed and profile timelines without putting I/O in Iced
//! widgets.

use super::*;
use iced::widget::{button, container, image, Column, Row, Space};
use iced::{Alignment, Background, Border, Element, Length};
use std::time::{SystemTime, UNIX_EPOCH};

const POST_CARD_GAP: f32 = 10.0;

/// A render-ready projection of one committed social post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SocialPost {
    pub(crate) id: String,
    pub(crate) author: PublicKey,
    pub(crate) author_name: String,
    pub(crate) timestamp_ms: u64,
    pub(crate) body: String,
    pub(crate) image: Option<iced::widget::image::Handle>,
    pub(crate) deleted: bool,
}

impl std::hash::Hash for SocialPost {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.author.hash(state);
        self.author_name.hash(state);
        self.timestamp_ms.hash(state);
        self.body.hash(state);
        self.image.is_some().hash(state);
        self.deleted.hash(state);
    }
}

/// Bounded local projection used by Home and profile pages.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub(crate) struct SocialFeedSnapshot {
    pub(crate) title: String,
    pub(crate) audience_label: String,
    pub(crate) posts: Vec<SocialPost>,
    pub(crate) loading: bool,
    pub(crate) syncing: bool,
    pub(crate) unavailable: bool,
    pub(crate) unauthorized: bool,
}

impl SocialFeedSnapshot {
    pub(crate) fn home() -> Self {
        Self {
            title: "Friends' posts".to_string(),
            audience_label: "Only you and accepted friends can see these posts".to_string(),
            posts: Vec::new(),
            loading: false,
            syncing: false,
            unavailable: false,
            unauthorized: false,
        }
    }

    pub(crate) fn profile(author_name: impl Into<String>) -> Self {
        Self {
            title: format!("{}'s timeline", author_name.into()),
            audience_label: "Friends-only timeline".to_string(),
            posts: Vec::new(),
            loading: false,
            syncing: false,
            unavailable: false,
            unauthorized: false,
        }
    }

    /// Keep the UI defensive if a caller accidentally hands it a stale or
    /// revoked projection. Deletion is terminal and deleted posts never render.
    pub(crate) fn visible_posts(&self) -> Vec<SocialPost> {
        let mut posts: Vec<_> = self.posts.iter().filter(|post| !post.deleted).cloned().collect();
        posts.sort_by(|a, b| b.timestamp_ms.cmp(&a.timestamp_ms).then_with(|| b.id.cmp(&a.id)));
        posts
    }
}

impl IcedChat {
   /// Build the Home projection from committed social-service data.
   pub(crate) fn social_home_snapshot(&self) -> SocialFeedSnapshot {
       let mut snapshot = SocialFeedSnapshot::home();
       let Some(storage) = self.storage.clone() else {
           snapshot.unavailable = true;
           return snapshot;
       };
       let service = boru_core::social::SocialService::new(storage, self.local_public);
       match service.list_feed(&self.friends, None, boru_core::social::MAX_SOCIAL_PAGE_SIZE) {
           Ok(posts) => snapshot.posts = posts.iter().map(|post| self.social_post(post)).collect(),
           Err(_) => snapshot.unavailable = true,
       }
       snapshot
   }

   /// Build a profile projection using the service's friendship boundary.
   pub(crate) fn social_profile_snapshot(
       &self,
       author: PublicKey,
       author_name: impl Into<String>,
   ) -> SocialFeedSnapshot {
       let mut snapshot = SocialFeedSnapshot::profile(author_name);
       let Some(storage) = self.storage.clone() else {
           snapshot.unavailable = true;
           return snapshot;
       };
       let service = boru_core::social::SocialService::new(storage, self.local_public);
       if author != self.local_public
           && !self
               .friends
               .get(&boru_core::friends::FriendId::from_public_key(author))
               .is_some_and(|record| {
                   record.relationship == boru_core::friends::FriendRelationship::Friends
               })
       {
           snapshot.unauthorized = true;
           return snapshot;
       }
       match service.list_author_posts(author, &self.friends, None, boru_core::social::MAX_SOCIAL_PAGE_SIZE) {
           Ok(posts) => snapshot.posts = posts.iter().map(|post| self.social_post(post)).collect(),
           Err(_) => snapshot.unavailable = true,
       }
       snapshot
   }

   fn social_post(&self, post: &boru_core::social::SocialPostRead) -> SocialPost {
       let author = PublicKey::from_bytes(&post.author_id).unwrap_or(self.local_public);
       let author_name = if author == self.local_public {
           self.local_label.clone()
       } else {
           self.names
               .get(&author)
               .cloned()
               .unwrap_or_else(|| author.to_string())
       };
       SocialPost {
           id: hex::encode(post.post_id),
           author,
           author_name,
           timestamp_ms: post.created_at_ms,
           body: post.body.clone(),
           image: None,
           deleted: false,
       }
   }
}

fn relative_time(timestamp_ms: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(timestamp_ms);
    let seconds = now.saturating_sub(timestamp_ms) / 1_000;
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3_599 => format!("{}m ago", seconds / 60),
        3_600..=86_399 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

fn card_style(theme: &iced::Theme) -> iced::widget::container::Style {
    let btheme = crate::theme::BoruTheme::for_theme(theme);
    iced::widget::container::Style {
        background: Some(Background::Color(crate::design_tokens::surface(theme))),
        border: Border {
            color: btheme.colors.border_muted,
            width: btheme.borders.hairline,
            radius: btheme.radii.card.into(),
        },
        ..Default::default()
    }
}

pub(crate) fn view_post_card(post: &SocialPost) -> Element<'static, AppMessage> {
    let name = post.author_name.clone();
    let author = post.author;
    let mut header = Row::new()
        .spacing(crate::design_tokens::SPACE_8)
        .align_y(Alignment::Center)
        .push(
            container(crate::fonts::type_role_text(
                crate::fonts::TypeRole::SectionTitle,
                name.chars().next().unwrap_or('?').to_string(),
            ))
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|theme| iced::widget::container::Style {
                background: Some(Background::Color(crate::design_tokens::surface_hover(theme))),
                border: Border {
                    radius: 20.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
        )
        .push(
            Column::new()
                .spacing(2.0)
                .push(crate::fonts::type_role_text(crate::fonts::TypeRole::Body, name))
                .push(crate::fonts::type_role_text(
                    crate::fonts::TypeRole::SupportingText,
                    relative_time(post.timestamp_ms),
                )),
        );

    // Identity is the only navigation affordance in the card. The service
    // remains responsible for deciding whether the target profile is readable.
    header = Row::new()
        .push(
            button(header)
                .on_press(AppMessage::OpenFriendProfile(author))
                .padding(0)
                .style(|_, _| iced::widget::button::Style {
                    background: None,
                    border: Border::default(),
                    ..Default::default()
                }),
        )
        .width(Length::Fill);

    let mut body = Column::new()
        .spacing(crate::design_tokens::SPACE_8)
        .push(crate::fonts::type_role_text(crate::fonts::TypeRole::Body, post.body.clone())
            .width(Length::Fill)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph));

    if let Some(handle) = post.image.clone() {
        body = body.push(
            image(handle)
                .width(Length::Fill)
                .height(Length::Fixed(240.0))
                .content_fit(iced::ContentFit::Contain),
        );
    }

    container(Column::new().spacing(crate::design_tokens::SPACE_8).push(header).push(body))
        .width(Length::Fill)
        .padding(crate::design_tokens::SPACE_12)
        .style(card_style)
        .into()
}

pub(crate) fn view_feed(snapshot: &SocialFeedSnapshot) -> Element<'static, AppMessage> {
    let posts = snapshot.visible_posts();
    let mut body = Column::new().spacing(POST_CARD_GAP);
    if snapshot.loading {
        body = body.push(crate::fonts::type_role_text(crate::fonts::TypeRole::SupportingText, "Loading posts…"));
    } else if snapshot.unauthorized {
        body = body.push(crate::fonts::type_role_text(
            crate::fonts::TypeRole::SupportingText,
            "This timeline is available only to accepted friends.",
        ));
    } else if snapshot.unavailable {
        body = body.push(crate::fonts::type_role_text(crate::fonts::TypeRole::SupportingText, "History still syncing"));
    } else if posts.is_empty() {
        body = body.push(crate::fonts::type_role_text(crate::fonts::TypeRole::SupportingText, "No posts yet. Posts from accepted friends will appear here."));
    } else {
        for post in posts {
            body = body.push(view_post_card(&post));
        }
    }
    if snapshot.syncing {
        body = body.push(crate::fonts::type_role_text(crate::fonts::TypeRole::SupportingText, "New posts will appear when synchronisation completes."));
    }

    container(
        Column::new()
            .spacing(crate::design_tokens::SPACE_8)
            .push(crate::fonts::type_role_text(crate::fonts::TypeRole::SectionTitle, snapshot.title.clone()))
            .push(crate::fonts::type_role_text(crate::fonts::TypeRole::SupportingText, snapshot.audience_label.clone()))
            .push(Space::new().height(crate::design_tokens::SPACE_4))
            .push(body),
    )
    .width(Length::Fill)
    .padding(crate::design_tokens::SPACE_16)
    .style(card_style)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn visible_posts_are_newest_first_and_tombstones_are_hidden() {
        let key = SecretKey::from_bytes(&[7; 32]).public();
        let post = |id: &str, timestamp_ms: u64, deleted: bool| SocialPost {
            id: id.to_string(),
            author: key,
            author_name: "Alice".to_string(),
            timestamp_ms,
            body: id.to_string(),
            image: None,
            deleted,
        };
        let snapshot = SocialFeedSnapshot {
            title: "Feed".to_string(),
            audience_label: "Friends".to_string(),
            posts: vec![post("old", 10, false), post("deleted", 30, true), post("new", 20, false)],
            loading: false,
            syncing: false,
            unavailable: false,
            unauthorized: false,
        };
        let visible = snapshot.visible_posts();
        assert_eq!(visible.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["new", "old"]);
    }
}
