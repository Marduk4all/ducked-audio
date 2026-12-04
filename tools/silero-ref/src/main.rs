//! Entwicklerwerkzeug für die eigene Silero-Implementierung (wird nicht ausgeliefert).
//!
//!   silero-ref export    <silero_vad.onnx> <gewichte.bin>
//!       Liest die 16-kHz-Gewichte aus dem ONNX-Modell und schreibt sie im
//!       eigenen Format (siehe tiu_audio_ducker_core::analysis::silero).
//!   silero-ref reference <silero_vad.onnx> <fixture.bin>
//!       Rechnet das feste Testsignal (tiu_audio_ducker_core::analysis::silero::reference_signal)
//!       mit tract und speichert Wahrscheinlichkeiten + Endzustand als Testfixture.
//!   silero-ref compare   <silero_vad.onnx> <datei.wav>
//!       Vergleicht tract und eigene Implementierung Frame für Frame.

use std::io::Write;

use anyhow::{Context, Result, bail};
use tiu_audio_ducker_core::analysis::silero::{self, FRAME, SileroVad};
use tract_onnx::prelude::*;
use tract_onnx::tract_core::ops::konst::Const;

fn load_typed(onnx: &str) -> Result<TypedModel> {
    tract_onnx::onnx()
        .model_for_path(onnx)?
        .with_input_fact(0, f32::fact([1, 576]).into())?
        .with_input_fact(1, f32::fact([2, 1, 128]).into())?
        .with_input_fact(2, tensor0(16000i64).into())?
        .into_typed()?
        .into_decluttered()
}

/// Konstante, die an Eingang `idx` des Knotens hängt.
fn const_input(m: &TypedModel, node: &TypedNode, idx: usize) -> Result<Arc<Tensor>> {
    let src = m.node(node.inputs[idx].node);
    src.op_as::<Const>()
        .map(|c| c.val().clone())
        .with_context(|| format!("Eingang {idx} von {} ist keine Konstante", node.name))
}

fn find<'a>(m: &'a TypedModel, pat: &str) -> Result<&'a TypedNode> {
    let hits: Vec<_> = m.nodes().iter().filter(|n| n.name.contains(pat)).collect();
    match hits.as_slice() {
        [n] => Ok(n),
        [] => bail!("kein Knoten enthält {pat:?}"),
        _ => bail!(
            "{pat:?} ist mehrdeutig: {:?}",
            hits.iter().map(|n| &n.name).collect::<Vec<_>>()
        ),
    }
}

fn f32s(t: &Tensor) -> Result<Vec<f32>> {
    Ok(t.to_plain_array_view::<f32>()?.iter().copied().collect())
}

fn export(onnx: &str, out: &str) -> Result<()> {
    let m = load_typed(onnx)?;
    let mut tensors: Vec<(String, Vec<u32>, Vec<f32>)> = Vec::new();

    let basis = m
        .nodes()
        .iter()
        .find(|n| n.name.contains("stft.forward_basis_buffer"))
        .context("STFT-Basis")?;
    let basis = basis
        .op_as::<Const>()
        .context("STFT-Basis keine Konstante")?
        .val()
        .clone();
    tensors.push(("stft.basis".into(), vec![258, 256], f32s(&basis)?));

    for i in 0..4 {
        let conv = find(&m, &format!("encoder.{i}/reparam_conv/Conv"))?;
        let w = const_input(&m, conv, 1)?;
        let b = const_input(&m, conv, 2)?;
        let dims: Vec<u32> = w.shape().iter().map(|d| *d as u32).collect();
        tensors.push((format!("enc{i}.w"), dims, f32s(&w)?));
        tensors.push((format!("enc{i}.b"), vec![b.len() as u32], f32s(&b)?));
    }

    // LSTM: Gemm = versteckter Zustand h, Gemm_1 = Eingang x. Gate-Reihenfolge i, f, g, o.
    for (gemm, wname, bname) in [
        ("Gemm.", "lstm.w_hh", "lstm.b_hh"),
        ("Gemm_1.", "lstm.w_ih", "lstm.b_ih"),
    ] {
        let (mut w, mut b) = (Vec::new(), Vec::new());
        for r in ["0..128", "128..256", "256..384", "384..512"] {
            let ein = find(&m, &format!("decoder/rnn/{gemm}ab.split-over-1.{r}"))?;
            w.extend(f32s(&*const_input(&m, ein, 1)?)?);
            let add = find(&m, &format!("decoder/rnn/{gemm}split-over-1.{r}"))?;
            b.extend(f32s(&*const_input(&m, add, 1)?)?);
        }
        tensors.push((wname.into(), vec![512, 128], w));
        tensors.push((bname.into(), vec![512], b));
    }

    let dw = m
        .nodes()
        .iter()
        .find(|n| n.name.contains("decoder.2/Conv.filters_as_co_ci"))
        .context("Decoder-Gewicht")?;
    tensors.push((
        "dec.w".into(),
        vec![128],
        f32s(dw.op_as::<Const>().context("dec.w")?.val())?,
    ));
    let db = m
        .nodes()
        .iter()
        .find(|n| n.name.contains("decoder.2/Conv.bias.reshape"))
        .context("Decoder-Bias")?;
    tensors.push((
        "dec.b".into(),
        vec![1],
        f32s(db.op_as::<Const>().context("dec.b")?.val())?,
    ));

    let mut f = std::fs::File::create(out)?;
    f.write_all(b"SVAD")?;
    f.write_all(&1u32.to_le_bytes())?;
    f.write_all(&(tensors.len() as u32).to_le_bytes())?;
    let mut total = 0;
    for (name, dims, data) in &tensors {
        let expected: u32 = dims.iter().product();
        assert_eq!(expected as usize, data.len(), "{name}: Form passt nicht");
        f.write_all(&(name.len() as u16).to_le_bytes())?;
        f.write_all(name.as_bytes())?;
        f.write_all(&[dims.len() as u8])?;
        for d in dims {
            f.write_all(&d.to_le_bytes())?;
        }
        for v in data {
            f.write_all(&v.to_le_bytes())?;
        }
        total += data.len();
        println!("{name:<10} {dims:?}");
    }
    println!("{} Tensoren, {total} Parameter → {out}", tensors.len());
    Ok(())
}

/// Silero über tract (Referenz). Gibt Wahrscheinlichkeiten und Endzustand zurück.
fn run_tract(onnx: &str, x: &[f32]) -> Result<(Vec<f32>, Vec<f32>)> {
    let plan = tract_onnx::onnx()
        .model_for_path(onnx)?
        .with_input_fact(0, f32::fact([1, 576]).into())?
        .with_input_fact(1, f32::fact([2, 1, 128]).into())?
        .with_input_fact(2, i64::scalar_fact().into())?
        .into_optimized()?
        .into_runnable()?;
    let mut state = Tensor::zero::<f32>(&[2, 1, 128])?;
    let mut ctx = vec![0f32; 64];
    let mut probs = Vec::new();
    for chunk in x.chunks(FRAME) {
        let mut f = ctx.clone();
        f.extend_from_slice(chunk);
        f.resize(576, 0.0);
        ctx = f[512..].to_vec();
        let inp = tract_ndarray::Array2::from_shape_vec((1, 576), f)?.into_tensor();
        let out = plan.run(tvec!(inp.into(), state.into(), tensor0(16000i64).into()))?;
        probs.push(f32s(&out[0])?[0]);
        state = out[1].clone().into_tensor();
    }
    Ok((probs, f32s(&state)?))
}

fn reference(onnx: &str, out: &str) -> Result<()> {
    let x = silero::reference_signal();
    let (probs, state) = run_tract(onnx, &x)?;
    let mut f = std::fs::File::create(out)?;
    f.write_all(&(probs.len() as u32).to_le_bytes())?;
    for v in probs.iter().chain(&state) {
        f.write_all(&v.to_le_bytes())?;
    }
    let active = probs.iter().filter(|p| **p > 0.5).count();
    println!(
        "{} Frames ({active} > 0.5), Zustand {} Werte → {out}",
        probs.len(),
        state.len()
    );
    Ok(())
}

fn compare(onnx: &str, wav: &str) -> Result<()> {
    let (buf, _) = tiu_audio_ducker_core::wav::read(wav)?;
    let mono = tiu_audio_ducker_core::AudioBuf::mono(buf.sr, buf.to_mono());
    let x = tiu_audio_ducker_core::resample::resample(&mono, silero::SAMPLE_RATE)?
        .channels
        .remove(0);

    let t = std::time::Instant::now();
    let (pt, st) = run_tract(onnx, &x)?;
    let dt_tract = t.elapsed();
    let mut vad = SileroVad::embedded()?;
    let t = std::time::Instant::now();
    let po = vad.process(&x);
    let dt_own = t.elapsed();

    let max = pt
        .iter()
        .zip(&po)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    let flips = pt
        .iter()
        .zip(&po)
        .filter(|(a, b)| (**a > 0.5) != (**b > 0.5))
        .count();
    let smax = st
        .iter()
        .zip(vad.state())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!(
        "{} Frames: max. Abweichung {max:.2e}, Zustand {smax:.2e}, abweichende Entscheidungen {flips}",
        pt.len()
    );
    println!("Laufzeit: tract {dt_tract:?}, eigene Implementierung {dt_own:?}");
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("export") if a.len() == 4 => export(&a[2], &a[3]),
        Some("reference") if a.len() == 4 => reference(&a[2], &a[3]),
        Some("compare") if a.len() == 4 => compare(&a[2], &a[3]),
        _ => bail!("Aufruf: silero-ref export|reference|compare <silero_vad.onnx> <datei>"),
    }
}
