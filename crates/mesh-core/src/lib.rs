//! Ядро терминального клиента «Дневник МЭШ».
//!
//! Здесь только то, что нужно для чтения данных: авторизация через mos.ru,
//! HTTP-клиент МЭШ, модели расписания, оценок, домашних заданий и профиля.
//!
//! В отличие от Android-версии нет UI-фреймворка, кэша в SharedPreferences,
//! виджетов, геймификации, ЦДЗ и ИИ. Состояние сессии — один JSON-файл
//! с правами 0600.

pub mod api;
pub mod auth;
pub mod error;
pub mod gpa;
pub mod model;
pub mod net;
pub mod region;
pub mod session;
pub mod store;

pub use api::MeshClient;
pub use error::{Error, Result};
pub use net::Http;
pub use session::Session;
pub use store::Store;
