use crate::{Call, Ctx, Out, Result, Tier};
use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{future::Future, marker::PhantomData, sync::Arc};

pub trait Tool: DeserializeOwned + JsonSchema + Send + 'static {
    const NAME: &'static str;
    const DESC: &'static str;
    fn tier(&self, _cx: &Ctx) -> Tier { Tier::Auto }
    fn reads(&self) -> bool { false }
    fn say(&self) -> String { Self::NAME.into() }
    fn run(self, cx: Ctx) -> impl Future<Output = Result<Out>> + Send;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spec { pub name: String, pub desc: String, pub schema: Value }

pub type Run = BoxFuture<'static, Result<Out>>;
pub type Each<'a> = dyn Fn(Call) -> BoxFuture<'a, Result<Out>> + Send + Sync + 'a;

pub trait DynTool: Send + Sync {
    fn spec(&self) -> Spec;
    fn name(&self) -> String { self.spec().name }
    fn reads(&self, _args: &Value) -> bool { false }
    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)>;
    fn each<'a>(&'a self, _args: &Value, _cx: &'a Ctx, _call: &'a Each<'a>) -> Option<BoxFuture<'a, Result<Out>>> { None }
}

pub struct Static<T>(PhantomData<fn() -> T>);

impl<T: Tool> DynTool for Static<T> {
    fn spec(&self) -> Spec { Spec { name: T::NAME.into(), desc: T::DESC.into(), schema: schema::<T>() } }
    fn name(&self) -> String { T::NAME.into() }
    fn reads(&self, args: &Value) -> bool { serde_json::from_value::<T>(args.clone()).is_ok_and(|t| t.reads()) }
    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let t: T = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        let c = cx.clone();
        Ok((t.tier(cx), t.say(), Box::pin(t.run(c))))
    }
}

pub fn stat<T: Tool>() -> Arc<dyn DynTool> { Arc::new(Static::<T>(PhantomData)) }

pub struct Reg(pub fn() -> Arc<dyn DynTool>);
inventory::collect!(Reg);

pub fn registry() -> Vec<Arc<dyn DynTool>> {
    let mut v: Vec<_> = inventory::iter::<Reg>.into_iter().map(|r| (r.0)()).collect();
    v.sort_by_key(|t| t.name());
    v
}

#[macro_export]
macro_rules! register {
    ($($t:ty),+ $(,)?) => { $($crate::inventory::submit! { $crate::Reg(|| $crate::stat::<$t>()) })+ };
}

pub fn schema<T: JsonSchema>() -> Value {
    let g = schemars::generate::SchemaSettings::draft07().with(|s| { s.inline_subschemas = true; s.meta_schema = None; });
    let mut v = g.into_generator().into_root_schema_for::<T>().to_value();
    strip(&mut v);
    v.as_object_mut().map(|m| m.remove("description"));
    v
}

fn strip(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for k in ["title", "format"] { if m.get(k).is_some_and(Value::is_string) { m.remove(k); } }
            m.remove("$schema");
            if m.get("default").is_some_and(|d| d.is_null() || *d == 0) { m.remove("default"); }
            if m.get("minimum").is_some_and(|d| *d == 0) { m.remove("minimum"); }
            if let Some(Value::Array(t)) = m.get_mut("type") {
                t.retain(|x| x != "null");
                if t.len() == 1 { let x = t.remove(0); m.insert("type".into(), x); }
            }
            m.values_mut().for_each(strip);
        }
        Value::Array(a) => a.iter_mut().for_each(strip),
        _ => {}
    }
}
