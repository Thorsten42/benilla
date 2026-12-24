//! The layer's state that lives as long as the process, as the DLL's statics do: one store of
//! values by type, held by the app and seated in each VM before its addons load ([`retain`]), so
//! a `/reload` or the next character's interface finds what the last one left. A VM the app never
//! seats (a test's) keeps a store of its own.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mlua::Lua;

type Values = HashMap<TypeId, Arc<dyn Any + Send + Sync>>;

/// The process's store; a clone shares it.
#[derive(Clone, Default)]
pub struct SessionStore(Arc<Mutex<Values>>);

/// Seat the process's store in a VM.
pub fn retain(lua: &Lua, store: SessionStore) {
    lua.set_app_data(store);
}

impl SessionStore {
    /// The value of type `T`, made with its default on first use; lock it for the access.
    fn value<T: Default + Send + 'static>(&self) -> Arc<Mutex<T>> {
        let mut values = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let value = values
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Arc::new(Mutex::new(T::default())) as Arc<dyn Any + Send + Sync>)
            .clone();
        drop(values);
        value.downcast::<Mutex<T>>().expect("one type per key")
    }

    /// Run `f` on the store's `T`, as the app's packet handlers write it with no VM at hand.
    pub fn with<T: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let value = self.value::<T>();
        let mut guard = value.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut guard)
    }
}

/// The store's value of type `T`, made with its default on first use; lock it for the access.
/// Never hold the lock across a Lua call.
pub fn handle<T: Default + Send + 'static>(lua: &Lua) -> Arc<Mutex<T>> {
    let store = match lua.app_data_ref::<SessionStore>() {
        Some(store) => store.clone(),
        None => {
            let store = SessionStore::default();
            lua.set_app_data(store.clone());
            store
        }
    };
    store.value::<T>()
}

/// Run `f` on the store's `T`.
pub fn with<T: Default + Send + 'static, R>(lua: &Lua, f: impl FnOnce(&mut T) -> R) -> R {
    let value = handle::<T>(lua);
    let mut guard = value.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

#[cfg(test)]
mod tests {
    use super::{retain, with, SessionStore};

    #[test]
    fn a_seated_store_outlives_its_vm() {
        let store = SessionStore::default();
        let first = mlua::Lua::new();
        retain(&first, store.clone());
        with(&first, |n: &mut u32| *n = 7);
        drop(first);
        let second = mlua::Lua::new();
        retain(&second, store);
        assert_eq!(with(&second, |n: &mut u32| *n), 7);
        let alone = mlua::Lua::new();
        assert_eq!(with(&alone, |n: &mut u32| *n), 0);
    }
}
