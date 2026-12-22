use godot::prelude::*;
use wasmi::{Caller, Engine, Error, Instance, Linker, Module, Store, Val};

struct Extension;

// The desktop and Android libraries share one .gdextension descriptor.
#[gdextension(entry_symbol = wasm_library_init)]
unsafe impl ExtensionLibrary for Extension {}

const SURFACE: &str = "spatial:system/surfaces@0.1.0";
const VOLUME: &str = "spatial:system/volumes@0.1.0";
const CLOCK: &str = "spatial:system/clock@0.1.0";
const WEATHER: &str = "spatial:system/weather@0.1.0";
const VOLUME_APPS: &[&str] = &["cube", "clock", "terrarium", "sky-window", "globe"];
const TIMED_APPS: &[&str] = &["clock", "terrarium", "sky-window", "globe"];
const WEATHER_APPS: &[&str] = &["terrarium", "sky-window", "globe"];

type Host = Gd<Node>;
type Guest = (Store<Host>, Instance);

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
    let size = len as u32 as usize * stride;
    let slice = mem
        .data(c)
        .get(offset..offset + size)
        .ok_or_else(|| Error::new("invalid guest buffer"))?;
    Ok(PackedByteArray::from(slice).to_variant())
}

/// The mesh's indices with the see-through triangles after the opaque ones, each kept in
/// order, as bytes, and how many indices come first. Doing this here keeps GDScript from
/// walking tens of thousands of triangles on the frame that receives the mesh.
fn clear_last(
    c: &Caller<Host>,
    ptr: i32,
    len: i32,
    rgba_ptr: i32,
    rgba_len: i32,
) -> Result<(PackedByteArray, i32), Error> {
    let mem = c
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| Error::new("missing guest memory"))?;
    let data = mem.data(c);
    let slice = |p: i32, n: usize| {
        let o = p as u32 as usize;
        data.get(o..o + n)
            .ok_or_else(|| Error::new("invalid guest buffer"))
    };
    let raw = slice(ptr, len as u32 as usize * 4)?;
    let rgba = slice(rgba_ptr, rgba_len as u32 as usize)?;
    let indices: Vec<u32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| u32::from_le_bytes(b))
        .collect();
    let opaque_at = |i: u32| rgba.get(i as usize * 4 + 3) == Some(&255);
    let mut out = Vec::with_capacity(raw.len());
    let mut clear = Vec::new();
    for t in indices.as_chunks::<3>().0 {
        let dest = if t.iter().all(|&i| opaque_at(i)) {
            &mut out
        } else {
            &mut clear
        };
        for i in t {
            dest.extend_from_slice(&i.to_le_bytes());
        }
    }
    let split = (out.len() / 4) as i32;
    out.extend_from_slice(&clear);
    Ok((PackedByteArray::from(out.as_slice()), split))
}

/// Writes an answer GDScript laid out in wit-bindgen's core ABI to the guest's return area.
fn write_answer(c: &mut Caller<Host>, ptr: i32, answer: Variant, size: usize) -> Result<(), Error> {
    let mem = c
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| Error::new("missing guest memory"))?;
    let bytes = answer.try_to::<PackedByteArray>().unwrap_or_default();
    let mut out = vec![0; size];
    if bytes.len() == size {
        out.copy_from_slice(bytes.as_slice());
    }
    mem.write(c, ptr as u32 as usize, &out)
        .map_err(|_| Error::new("invalid return pointer"))
}

fn instantiate(data: &[u8], app: &str, host: Host) -> Result<Guest, Error> {
    let engine = Engine::default();
    let module = Module::new(&engine, data)?;
    let mut store = Store::new(&engine, host);
    let mut linker = Linker::<Host>::new(&engine);
    if VOLUME_APPS.contains(&app) {
        linker.func_wrap(
            VOLUME,
            "[constructor]volume",
            |mut c: Caller<Host>, x: f32, y: f32, z: f32| {
                c.data_mut()
                    .call("_volume", &[x.to_variant(), y.to_variant(), z.to_variant()]);
                1_i32
            },
        )?;
        linker.func_wrap(VOLUME, "[resource-drop]volume", drop_resource)?;
        linker.func_wrap(
            VOLUME,
            "[method]volume.update",
            |mut c: Caller<Host>,
             _: i32,
             p: i32,
             pn: i32,
             n: i32,
             nn: i32,
             r: i32,
             rn: i32,
             i: i32,
             in_: i32|
             -> Result<(), Error> {
                let (order, split) = clear_last(&c, i, in_, r, rn)?;
                let args = [
                    bytes(&c, p, pn, 4)?,
                    bytes(&c, n, nn, 4)?,
                    bytes(&c, r, rn, 1)?,
                    order.to_variant(),
                    split.to_variant(),
                ];
                c.data_mut().call("_draw_mesh", &args);
                Ok(())
            },
        )?;
        linker.func_wrap(
            VOLUME,
            "[method]volume.set-collider",
            |mut c: Caller<Host>, _: i32, p: i32, pn: i32, i: i32, in_: i32| -> Result<(), Error> {
                let args = [bytes(&c, p, pn, 4)?, bytes(&c, i, in_, 4)?];
                c.data_mut().call("_set_collider", &args);
                Ok(())
            },
        )?;
    } else {
        linker.func_wrap(
            SURFACE,
            "[constructor]window",
            |mut c: Caller<Host>, w: i32, h: i32| {
                c.data_mut()
                    .call("_window", &[w.to_variant(), h.to_variant()]);
                1_i32
            },
        )?;
        linker.func_wrap(SURFACE, "[resource-drop]window", drop_resource)?;
        linker.func_wrap(
            SURFACE,
            "[method]window.update",
            |mut c: Caller<Host>, _: i32, p: i32, len: i32| -> Result<(), Error> {
                let rgba = bytes(&c, p, len, 1)?;
                c.data_mut().call("_draw_pixels", &[rgba]);
                Ok(())
            },
        )?;
    }
    if TIMED_APPS.contains(&app) {
        linker.func_wrap(
            CLOCK,
            "now",
            |mut c: Caller<Host>, p: i32| -> Result<(), Error> {
                let mem = c
                    .get_export("memory")
                    .and_then(|e| e.into_memory())
                    .ok_or_else(|| Error::new("missing clock memory"))?;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let mut time = [0; 12];
                time[..8].copy_from_slice(&now.as_secs().to_le_bytes());
                mem.write(&mut c, p as usize, &time)
                    .map_err(|_| Error::new("invalid clock pointer"))
            },
        )?;
        linker.func_wrap(
            CLOCK,
            "utc-offset",
            |mut c: Caller<Host>, s: i64, ns: i32| {
                c.data_mut()
                    .call("_offset", &[s.to_variant(), ns.to_variant()])
                    .to::<i32>()
            },
        )?;
    }
    if WEATHER_APPS.contains(&app) {
        linker.func_wrap(WEATHER, "here", |mut c: Caller<Host>, p: i32| {
            let answer = c.data_mut().call("here_bytes", &[]);
            write_answer(&mut c, p, answer, 12)
        })?;
        linker.func_wrap(
            WEATHER,
            "at",
            |mut c: Caller<Host>, lat: f32, lon: f32, p: i32| {
                let answer = c
                    .data_mut()
                    .call("at_bytes", &[lat.to_variant(), lon.to_variant()]);
                write_answer(&mut c, p, answer, 36)
            },
        )?;
    }
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    Ok((store, instance))
}

fn drop_resource(mut c: Caller<Host>, id: i32) {
    c.data_mut().call("_drop", &[id.to_variant()]);
}

#[godot_api]
impl SpatialGuest {
    #[func]
    fn open(&mut self, data: PackedByteArray, app: GString, host: Host) -> bool {
        match instantiate(data.as_slice(), &app.to_string(), host) {
            Ok(guest) => {
                self.guest = Some(guest);
                true
            }
            Err(e) => {
                godot_error!("Cannot load {app}: {e}");
                false
            }
        }
    }

    #[func]
    fn function(&mut self, name: GString, args: VarArray) {
        let Some((store, instance)) = self.guest.as_mut() else {
            return;
        };
        let Some(f) = instance.get_func(&*store, &name.to_string()) else {
            godot_error!("Missing export {name}");
            return;
        };
        let inputs: Vec<_> = args
            .iter_shared()
            .map(|v| match v.get_type() {
                VariantType::FLOAT => Val::F32(v.to::<f32>().into()),
                _ => Val::I32(v.to::<i32>()),
            })
            .collect();
        if let Err(e) = f.call(store, &inputs, &mut []) {
            godot_error!("{name}: {e}");
        }
    }
}
