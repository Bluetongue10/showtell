//! Writes a still of an area of the X display in `DISPLAY` as a PNG, shrunk to a size, as
//! `showtell check` takes one. `scripts/make-check-fixtures.sh` uses it.
//! Usage: `cargo run -p showtell-media --example still -- <x> <y> <w> <h> <width> <height> <out.png>`.

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [x, y, w, h, width, height, out] = &args[..] else { anyhow::bail!("usage: still <x> <y> <w> <h> <width> <height> <out.png>") };
    let n = |v: &String| v.parse::<i32>().with_context(|| format!("{v:?} is not a number"));
    let still = showtell_media::preview::grab_x11_sized([n(x)?, n(y)?, n(w)?, n(h)?], (n(width)? as u32, n(height)? as u32))?;
    let picture = showtell_core::check::from_rgb(still.width, still.height, &still.rgb).context("the still has the wrong number of pixels")?;
    picture.save_png(out)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("still reads an X display, which this system does not have");
}
