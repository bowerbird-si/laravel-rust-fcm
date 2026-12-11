//! A message read from JSON, then written as FCM receives it.
//!
//! The input is JSON. What comes out is one JSON object, whatever came in: the processors that add the
//! two APNs fields run over options of any shape.
#![no_main]

use laravel_rust_fcm_core::{payload, target_of, to_token, validate};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Ok(message) = serde_json::from_slice::<laravel_rust_fcm_core::FcmMessage>(input) else {
        return;
    };
    let prepared = payload(&message);
    assert_eq!(prepared.is_ok(), validate(&message).is_ok(), "checked one way and refused another");

    let Ok(prepared) = prepared else {
        return;
    };
    assert!(prepared.is_object(), "a message was written that is not an object");

    // The target of a multicast replaces every other, at the end: `topic`, `condition` and `fid`.
    let sent = to_token(&prepared, "a-device-token").expect("a prepared message prepares again");
    assert_eq!(sent["token"], "a-device-token");
    assert!(
        sent.get("topic").is_none() && sent.get("condition").is_none() && sent.get("fid").is_none(),
        "another target survived a send to a token"
    );
    assert_eq!(target_of(&sent).value(), "a-device-token");

    // The topic a notifiable is routed to replaces every other target as well.
    let routed = laravel_rust_fcm_core::to_topic(&prepared, "news");
    assert_eq!(routed["topic"], "news");
    assert!(
        routed.get("token").is_none() && routed.get("condition").is_none() && routed.get("fid").is_none(),
        "another target survived the route"
    );
    assert_eq!(target_of(&routed).value(), "news");

    // Writing it again changes nothing.
    assert_eq!(to_token(&sent, "a-device-token").expect("it prepares again"), sent);
});
