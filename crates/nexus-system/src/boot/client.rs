//! Asking `org.nexusos.Boot1`. Each call waits, a password question included,
//! so it is made from a thread of its own.

use super::{BUS_NAME, BUS_PATH, Choices, Found, State};
use futures_lite::{FutureExt, StreamExt};
use zbus::{Connection, MatchRule, MessageStream, message::Type};

fn words(e: zbus::Error) -> String {
    match &e {
        zbus::Error::MethodError(name, _, _)
            if name.as_str().ends_with("AccessDenied")
                || name.as_str().ends_with("NotAuthorized") =>
        {
            "Not allowed: the password was refused or not given".into()
        }
        _ => crate::dbus::reason(&e),
    }
}

fn call<B, R>(method: &str, body: &B) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'a> zbus::zvariant::DynamicDeserialize<'a>,
{
    async_io::block_on(async {
        let conn = Connection::system().await.map_err(words)?;
        let reply = conn
            .call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), method, body)
            .await
            .map_err(words)?;
        reply.body().deserialize::<R>().map_err(words)
    })
}

pub fn state() -> Result<State, String> {
    let json: String = call("State", &())?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

pub fn apply(choices: &Choices) -> Result<(), String> {
    let json = serde_json::to_string(choices).map_err(|e| e.to_string())?;
    call("Apply", &(json,))
}

/// `Ok(true)`: the caller is to ask logind for the firmware's settings.
pub fn restart_into(key: &str) -> Result<bool, String> {
    call::<_, String>("RestartInto", &(key,)).map(|s| s == "firmware")
}

pub fn put_first() -> Result<(), String> {
    call("PutFirst", &())
}

pub fn restore() -> Result<(), String> {
    call("Restore", &())
}

/// `found` hears of each system as the disks are looked through.
pub fn scan(mut found: impl FnMut(Found)) -> Result<Vec<Found>, String> {
    async_io::block_on(async {
        let conn = Connection::system().await.map_err(words)?;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(BUS_NAME)
            .map_err(words)?
            .member("Found")
            .map_err(words)?
            .build();
        let mut signals = MessageStream::for_match_rule(rule, &conn, None)
            .await
            .map_err(words)?;
        let call = conn.call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), "Scan", &());
        let mut call = std::pin::pin!(call);
        loop {
            let heard = async {
                match signals.next().await {
                    Some(Ok(message)) => Ok(message),
                    _ => std::future::pending().await,
                }
            };
            let reply = async { Err((&mut call).await) };
            match heard.or(reply).await {
                Ok(message) => {
                    if let Ok(text) = message.body().deserialize::<String>()
                        && let Ok(one) = serde_json::from_str(&text)
                    {
                        found(one);
                    }
                }
                Err(reply) => {
                    let text: String = reply.map_err(words)?.body().deserialize().map_err(words)?;
                    return serde_json::from_str(&text).map_err(|e| e.to_string());
                }
            }
        }
    })
}
