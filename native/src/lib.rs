use godot::prelude::*;
use wasmi::{Caller, Engine, Error, Instance, Linker, Module, Store, Val};

struct Extension;

// Loaded through godot/spatial_runtime.gdextension on Windows and Android.
#[gdextension(entry_symbol = spatial_runtime_init)]
unsafe impl ExtensionLibrary for Extension {}

const SURFACES: &str = "spatial:system/surfaces@0.1.0";
const VOLUMES: &str = "spatial:system/volumes@0.1.0";
const CLOCK: &str = "spatial:system/clock@0.1.0";

/// The GDScript object that implements the imports (godot/guest.gd). Kept by ID:
/// it owns this guest, and a strong reference back would keep both alive.
type Host = InstanceId;
type Guest = (Store<Host>, Instance);

/// One core module of a wit-bindgen 0.64 component, run in Wasmi. Imports are
/// linked only for the interfaces it is opened with, and each import calls a
/// method of the host object. A host method that returns a String traps the guest.
#[derive(GodotClass)]
#[class(base=RefCounted, init)]
struct SpatialGuest {
    guest: Option<Guest>,
}

// Guest allocations can be reused as soon as an import returns. Copy only
// the supplied slices here, never expose a pointer into Wasmi to GDScript.
fn bytes(c: &Caller<Host>, ptr: i32, len: i32, stride: usize) -> Result<Variant, Error> {
    let mem = c
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| Error::new("missing guest memory"))?;
    let offset = ptr as u32 as usize;
    let size = (len as u32 as usize)
        .checked_mul(stride)
        .ok_or_else(|| Error::new("invalid guest buffer"))?;
    let slice = mem
        .data(c)
        .get(offset..offset.saturating_add(size))
        .ok_or_else(|| Error::new("invalid guest buffer"))?;
    Ok(PackedByteArray::from(slice).to_variant())
}

/// Calls the host method `name`. A String result is a refusal and traps the guest.
fn host(c: &mut Caller<Host>, name: &str, args: &[Variant]) -> Result<Variant, Error> {
    let mut object = Gd::<Object>::try_from_instance_id(*c.data())
        .map_err(|_| Error::new("the host object is gone"))?;
    let result = object.call(name, args);
    match result.try_to::<GString>() {
        Ok(refusal) => Err(Error::new(format!("{name}: {refusal}"))),
        Err(_) => Ok(result),
    }
}

fn int(v: Variant) -> Result<i64, Error> {
    v.try_to::<i64>()
        .map_err(|_| Error::new("host returned no number"))
}

fn link(linker: &mut Linker<Host>, interfaces: &[String]) -> Result<(), Error> {
    if interfaces.iter().any(|i| i == "surfaces") {
        linker.func_wrap(
            SURFACES,
            "[constructor]window",
            |mut c: Caller<Host>, w: i32, h: i32| -> Result<i32, Error> {
                let id = host(&mut c, "window_new", &[w.to_variant(), h.to_variant()])?;
                Ok(int(id)? as i32)
            },
        )?;
        linker.func_wrap(
            SURFACES,
            "[resource-drop]window",
            |mut c: Caller<Host>, handle: i32| -> Result<(), Error> {
                host(&mut c, "window_drop", &[handle.to_variant()]).map(drop)
            },
        )?;
        linker.func_wrap(
            SURFACES,
            "[method]window.update",
            |mut c: Caller<Host>, handle: i32, p: i32, len: i32| -> Result<(), Error> {
                let rgba = bytes(&c, p, len, 1)?;
                host(&mut c, "window_update", &[handle.to_variant(), rgba]).map(drop)
            },
        )?;
    }
    if interfaces.iter().any(|i| i == "volumes") {
        linker.func_wrap(
            VOLUMES,
            "[constructor]volume",
            |mut c: Caller<Host>, x: f32, y: f32, z: f32| -> Result<i32, Error> {
                let args = [x.to_variant(), y.to_variant(), z.to_variant()];
                Ok(int(host(&mut c, "volume_new", &args)?)? as i32)
            },
        )?;
        linker.func_wrap(
            VOLUMES,
            "[resource-drop]volume",
            |mut c: Caller<Host>, handle: i32| -> Result<(), Error> {
                host(&mut c, "volume_drop", &[handle.to_variant()]).map(drop)
            },
        )?;
        linker.func_wrap(
            VOLUMES,
            "[method]volume.update",
            |mut c: Caller<Host>,
             handle: i32,
             p: i32,
             pn: i32,
             n: i32,
             nn: i32,
             r: i32,
             rn: i32,
             i: i32,
             in_: i32|
             -> Result<(), Error> {
                let args = [
                    handle.to_variant(),
                    bytes(&c, p, pn, 4)?,
                    bytes(&c, n, nn, 4)?,
                    bytes(&c, r, rn, 1)?,
                    bytes(&c, i, in_, 4)?,
                ];
                host(&mut c, "volume_update", &args).map(drop)
            },
        )?;
        linker.func_wrap(
            VOLUMES,
            "[method]volume.set-collider",
            |mut c: Caller<Host>,
             handle: i32,
             p: i32,
             pn: i32,
             i: i32,
             in_: i32|
             -> Result<(), Error> {
                let args = [
                    handle.to_variant(),
                    bytes(&c, p, pn, 4)?,
                    bytes(&c, i, in_, 4)?,
                ];
                host(&mut c, "volume_set_collider", &args).map(drop)
            },
        )?;
    }
    if interfaces.iter().any(|i| i == "clock") {
        linker.func_wrap(
            CLOCK,
            "now",
            |mut c: Caller<Host>, p: i32| -> Result<(), Error> {
                let seconds = int(host(&mut c, "clock_now", &[])?)?;
                let mem = c
                    .get_export("memory")
                    .and_then(|e| e.into_memory())
                    .ok_or_else(|| Error::new("missing clock memory"))?;
                // datetime { seconds: s64, nanoseconds: u32 }; apps get whole seconds.
                let mut time = [0; 12];
                time[..8].copy_from_slice(&seconds.to_le_bytes());
                mem.write(&mut c, p as u32 as usize, &time)
                    .map_err(|_| Error::new("invalid clock pointer"))
            },
        )?;
        linker.func_wrap(
            CLOCK,
            "utc-offset",
            |mut c: Caller<Host>, s: i64, ns: i32| -> Result<i32, Error> {
                let offset = host(
                    &mut c,
                    "clock_utc_offset",
                    &[s.to_variant(), ns.to_variant()],
                )?;
                Ok(int(offset)? as i32)
            },
        )?;
    }
    Ok(())
}

fn instantiate(data: &[u8], interfaces: &[String], host: Host) -> Result<Guest, Error> {
    let engine = Engine::default();
    let module = Module::new(&engine, data)?;
    let mut store = Store::new(&engine, host);
    let mut linker = Linker::<Host>::new(&engine);
    link(&mut linker, interfaces)?;
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    Ok((store, instance))
}

#[godot_api]
impl SpatialGuest {
    /// Instantiates `data` with the imports of `interfaces` (surfaces, volumes,
    /// clock) calling into `host`. Returns why it failed, or an empty string.
    #[func]
    fn open(
        &mut self,
        data: PackedByteArray,
        interfaces: PackedStringArray,
        host: Gd<Object>,
    ) -> GString {
        let interfaces: Vec<String> = interfaces
            .as_slice()
            .iter()
            .map(|s| s.to_string())
            .collect();
        match instantiate(data.as_slice(), &interfaces, host.instance_id()) {
            Ok(guest) => {
                self.guest = Some(guest);
                GString::new()
            }
            Err(e) => GString::from(e.to_string().as_str()),
        }
    }

    #[func]
    fn has(&self, name: GString) -> bool {
        self.guest
            .as_ref()
            .is_some_and(|(store, instance)| instance.get_func(store, &name.to_string()).is_some())
    }

    /// Calls an export that takes scalars and returns nothing. Floats become f32
    /// and everything else i32. Returns the trap, or an empty string.
    #[func]
    fn invoke(&mut self, name: GString, args: VarArray) -> GString {
        let Some((store, instance)) = self.guest.as_mut() else {
            return "not open".into();
        };
        let Some(f) = instance.get_func(&*store, &name.to_string()) else {
            return GString::from(format!("missing export {name}").as_str());
        };
        let inputs: Vec<_> = args
            .iter_shared()
            .map(|v| match v.get_type() {
                VariantType::FLOAT => Val::F32(v.to::<f32>().into()),
                _ => Val::I32(v.to::<i32>()),
            })
            .collect();
        match f.call(store, &inputs, &mut []) {
            Ok(()) => GString::new(),
            Err(e) => GString::from(format!("{name}: {e}").as_str()),
        }
    }

    /// Calls an export that takes and returns i32s, as the canonical ABI's
    /// `cabi_realloc`, an export with its arguments in memory, and its post-return
    /// do. Returns the results as an Array of ints, or the trap as a String.
    #[func]
    fn call_values(&mut self, name: GString, args: PackedInt32Array) -> Variant {
        let Some((store, instance)) = self.guest.as_mut() else {
            return "not open".to_variant();
        };
        let Some(f) = instance.get_func(&*store, &name.to_string()) else {
            return format!("missing export {name}").to_variant();
        };
        let inputs: Vec<_> = args.as_slice().iter().map(|&v| Val::I32(v)).collect();
        let mut outputs = vec![Val::I32(0); f.ty(&*store).results().len()];
        if let Err(e) = f.call(&mut *store, &inputs, &mut outputs) {
            return format!("{name}: {e}").to_variant();
        }
        let mut results = VarArray::new();
        for v in outputs {
            match v {
                Val::I32(v) => results.push(&v.to_variant()),
                Val::I64(v) => results.push(&v.to_variant()),
                _ => {
                    return format!("{name}: returned a value that is not an integer").to_variant();
                }
            }
        }
        results.to_variant()
    }

    /// `len` bytes of guest memory from `ptr`, or why they cannot be read.
    #[func]
    fn read(&self, ptr: i64, len: i64) -> Variant {
        let Some((store, instance)) = self.guest.as_ref() else {
            return "not open".to_variant();
        };
        let Some(mem) = instance.get_memory(store, "memory") else {
            return "missing guest memory".to_variant();
        };
        let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len)) else {
            return "invalid guest buffer".to_variant();
        };
        match mem.data(store).get(start..start.saturating_add(len)) {
            Some(slice) => PackedByteArray::from(slice).to_variant(),
            None => "invalid guest buffer".to_variant(),
        }
    }

    /// Writes `bytes` into guest memory at `ptr`. Returns why not, or an empty string.
    #[func]
    fn write(&mut self, ptr: i64, bytes: PackedByteArray) -> GString {
        let Some((store, instance)) = self.guest.as_mut() else {
            return "not open".into();
        };
        let Some(mem) = instance.get_memory(&*store, "memory") else {
            return "missing guest memory".into();
        };
        let Ok(start) = usize::try_from(ptr) else {
            return "invalid guest buffer".into();
        };
        match mem.write(store, start, bytes.as_slice()) {
            Ok(()) => GString::new(),
            Err(_) => "invalid guest buffer".into(),
        }
    }
}
