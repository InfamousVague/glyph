//! Chats marked as one person's, across networks. Every change is an entry of its own in one text, which each device of
//! the account joins with its own: the newest entry about a chat or a person is what counts, on whichever device it was
//! written. So taking a chat out is an entry too.
use crate::list::people::{Links, merge};
use crate::{calls, wire};

wire! {
    pub struct ChatLinkResult {
        pub kept: String,
        pub person: String,
    }

    /// Someone with chats on several networks.
    pub struct ChatPerson {
        pub id: String,
        /// The addresses of their chats, in the order they were linked.
        pub chats: Vec<String>,
        /// The one they were last chosen to be written to on.
        pub chosen: Option<String>,
        /// When that was, in microseconds.
        pub chosen_at: i64,
    }
}

calls! {
    now {
        /// The stable address in the synced inbox_links record. The phone's own
        /// thread numbers can differ between devices, so it supplies the peer.
        pub fn linked_chat_address(network: Option<&str>, chat: &str) -> String {
            format!("{}:{chat}", network.unwrap_or("text"))
        }
        pub fn chat_link(kept: &str, chat: &str, other: &str, now: i64) -> ChatLinkResult {
            let mut links = read(kept);
            let person = links.link(chat, other, now);
            ChatLinkResult { kept: links.text().into(), person }
        }

        /// Every person with a chat linked, by what is kept.
        pub fn chat_people(kept: &str) -> Vec<ChatPerson> {
            let links = read(kept);
            let person = |id: &String| {
                let (chosen, chosen_at) = links.chosen(id).map_or((None, 0), |it| (Some(it.0.into()), it.1));
                ChatPerson { id: id.into(), chats: links.chats_of(id).to_owned(), chosen, chosen_at }
            };
            links.people().map(person).collect()
        }
        /// What is to be kept of this and of what another device has, the same on both.
        pub fn chat_links_joined(ours: &str, theirs: &str) -> String {
            merge(ours, theirs)
        }
        /// Makes two chats one person's, with every chat that either was linked to. `person` is their id where neither was.
        pub fn chats_linked(kept: &str, chat: &str, other: &str, person: &str, now: i64) -> String {
            let mut links = read(kept);
            links.link_as(chat, other, || person.into(), now);
            links.text().into()
        }
        /// Takes a chat from the person it is linked to.
        pub fn chat_unlinked(kept: &str, chat: &str, now: i64) -> String {
            let mut links = read(kept);
            links.unlink(chat, now);
            links.text().into()
        }
        /// Every chat of a person on its own again.
        pub fn chats_separated(kept: &str, person: &str, now: i64) -> String {
            let mut links = read(kept);
            links.separate(person, now);
            links.text().into()
        }
        /// The person is written to on this chat from now on.
        pub fn chat_chosen(kept: &str, person: &str, chat: &str, now: i64) -> String {
            let mut links = read(kept);
            links.choose(person, chat, now);
            links.text().into()
        }
    }
}

fn read(kept: &str) -> Links {
    let mut links = Links::default();
    links.read(kept);
    links
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn addresses_keep_their_service_and_all_parts_of_the_chat_id() {
        assert_eq!(linked_chat_address(Some("telegram"), "1"), "telegram:1");
        assert_eq!(linked_chat_address(Some("discord"), "guild:3"), "discord:guild:3");
        assert_eq!(linked_chat_address(None, "@jo"), "text:@jo");
    }

    #[test]
    fn a_second_link_keeps_the_person_and_the_original_twelve_hex_digit_format() {
        let first = chat_link("", "telegram:t-kev", "discord:d-kev", 1);
        assert_eq!(first.person.len(), 12);
        assert!(first.person.bytes().all(|b| b.is_ascii_hexdigit()));
        let next = chat_link(&first.kept, "text:kevin", "discord:d-kev", 2);
        assert_eq!(next.person, first.person);
        assert_eq!(chat_people(&next.kept)[0].chats.len(), 3);
    }
}
