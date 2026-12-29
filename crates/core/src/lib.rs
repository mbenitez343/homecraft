//! Homecraft's platform-free core: repository parsing, the merged catalog and
//! the persistent configuration. Nothing here touches SDL, Luna or the network,
//! so all of it is tested on the development machine.

pub mod catalog;
pub mod category;
pub mod config;
pub mod date;
pub mod order;
pub mod repo;
pub mod source;
pub mod url;
pub mod version;
