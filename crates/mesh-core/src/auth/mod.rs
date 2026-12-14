//! Авторизация mos.ru → МЭШ: регистрация клиента, PKCE, обмен кода,
//! обновление токенов и разбор JWT.

pub mod jwt;
pub mod oauth;
pub mod pkce;
pub mod qr;
pub mod serve;

pub use oauth::{
    begin, finish, refresh_mesh, refresh_mos, MeshTokens, PendingLogin, RefreshOutcome,
};
