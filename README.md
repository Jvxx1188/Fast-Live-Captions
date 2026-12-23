<div align="center">

<img src="images/icon.png" width="88" alt="">

# Fast Live Captions

**Real-time captions for anything playing on your PC, in English and Spanish.**<br>
Offline. No GPU. 0% CPU in silence.

[![Release](https://img.shields.io/github/v/release/Jvxx1188/Fast-Live-Captions?style=for-the-badge&color=4c8dff&label=release)](https://github.com/Jvxx1188/Fast-Live-Captions/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows%2011-x64-3b2a6e?style=for-the-badge)
![Rust](https://img.shields.io/badge/Rust-Win32-b7410e?style=for-the-badge&logo=rust&logoColor=white)
![Offline](https://img.shields.io/badge/100%25-offline-1f7a5c?style=for-the-badge)

<img src="images/demo.webp" width="820" alt="Captions appear in yellow, settle in white or blue, and a click on the word issue opens its dictionary card">

<sub>Drawn by the app itself from a sample conversation.</sub>

### [⬇️ Download for Windows](https://github.com/Jvxx1188/Fast-Live-Captions/releases/latest)

</div>

Extract the `.zip` and open `Fast Live Captions.exe`. The speech model and the dictionary are already inside. The app is not code-signed, so Windows may show a warning the first time.

## ✨ Features

| | |
|---|---|
| 🎧 **Hears everything** | Videos, games and calls: whatever comes out of your speakers or headset. |
| 📌 **Text that stays put** | Once a word settles it never changes, and lines slide up smoothly, so you don't lose your place. |
| 🎨 **Shows its doubt** | Each word's color tells you how much to trust it. Set how strong the blue is, or turn it off. |
| ⚡ **Pick your speed** | From economy, for games and VR, to real time. |
| 📖 **Click any word** | See its translation, its meaning in English or Spanish, and an example. |
| 🎮 **Stays out of the way** | A small bar that never takes focus from your game. Move it, resize it, or lock it so clicks go through. |
| 🔒 **Private** | Audio and text never leave the PC and are never saved. |

### What the colors mean

<img src="images/captions.png" width="620" alt="Caption bar with white, blue and yellow words">

- 🟡 **Yellow**: just heard, may still change
- ⚪ **White**: settled, and the model is sure
- 🔵 **Blue**: settled, but the model has doubts. The bluer, the less sure

### Click a word

<img src="images/dictionary.png" width="820" alt="Dictionary cards for issue and encuentro">

## 📊 Measured, not guessed

**Light enough to leave open.** On a Ryzen 5 5600, using about 1 GB of RAM:

| Situation | Total CPU |
|---|---|
| Silence | **0%** |
| Economy, with speech | **1.4%** |
| Balanced, with speech | **4% to 7%** |

**Choose your speed.** Measured on 62 accented clips of nonstop speech, as if they were live:

| Speed | Word appears after | Word settles after | Word error rate | Total CPU |
|---|---|---|---|---|
| Balanced | 1.0 s | 1.9 s | 9.0% | 7% |
| Fast | 0.75 s | 1.3 s | 8.9% | 13% |
| Real time | 0.65 s | 1.0 s | 10.8% | 18% |

**Picked for hard accents.** I compared models on 245 real clips across 25 accents ([EdAcc](https://groups.inf.ed.ac.uk/edacc/) for English, plus Argentinian, Chilean and Colombian Spanish):

| Model | Word error rate |
|---|---|
| 🏆 **Parakeet TDT 0.6B v3** | **9.6%** |
| Parakeet Ultra | 10.7% |
| Parakeet Redux | 15.8% |
| Nemotron 3.5 streaming (560 ms) | 19.0% |

**Steady text costs little.** Settling words early took errors from 10.2% to 10.9% on 124 of those clips.

**The colors are honest.** Over 2,658 words with blue set to Strong, only 3% of the white ones were wrong, and the blue ones held 72% of all errors. The default, Light, tints only the 6% most doubtful words.

<sub>There are few clips per accent, so these numbers are approximate. CPU use has not been measured with a game or VR running yet.</sub>

## ⚙️ How it works

```mermaid
flowchart LR
    A["🔊 Windows sound<br>WASAPI loopback"] --> B["Voice detector<br>Silero VAD"]
    B -->|speech only| C["Speech model<br>Parakeet v3"]
    C -->|a new guess<br>about every second| D["Steady text<br>settled or open"]
    D --> E["Caption bar<br>Win32 + GDI"]
    E -->|click| F["Dictionary<br>searched on disk"]
```

The model rereads the open phrase about once a second, and each guess may differ from the last. The app aligns every new guess with what is already on screen, and settles the words that can no longer change.

| File | What it does |
|---|---|
| [`engine.rs`](app/src/engine.rs) | Voice detection, recognition and splitting of long phrases |
| [`steady.rs`](app/src/steady.rs) | Aligns each guess with the text on screen |
| [`ui.rs`](app/src/ui.rs) | Bar, animations, word card and menu, with no embedded browser |
| [`dict.rs`](app/src/dict.rs) | Binary search in a 50 MB dictionary without loading it into memory |
| [`tools`](app/tools) | Scripts that built the dictionary and the animation above |

## 🛠️ Build it yourself

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Jvxx1188/Fast-Live-Captions.git
cd Fast-Live-Captions
powershell -ExecutionPolicy Bypass -File setup.ps1
```

The script downloads the speech model (about 480 MB), checks it, unpacks the dictionary and builds the app. [GUIDE.txt](GUIDE.txt) explains every menu option.

## 🚧 Limits

- The bar does not show over exclusive full-screen games or inside a VR headset. Borderless window works around the first one.
- The dictionary does not read the whole sentence, so it may show another sense of a word.

## 📜 Credits and licenses

- **Speech model:** [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), CC BY 4.0, converted by the sherpa-onnx project. It ships unmodified in the release package.
- **Engine:** [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), Apache 2.0. **Voice detector:** [Silero VAD](https://github.com/snakers4/silero-vad), MIT. License texts are in [licenses](licenses).
- **Dictionary:** adapted from the English and Spanish [Wiktionary](https://www.wiktionary.org/) through [kaikki.org](https://kaikki.org/), with examples from [Tatoeba](https://tatoeba.org/) (CC BY 2.0). It was filtered, shortened and reorganized. `dictionary.zip` is distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Built with help from Claude, by Anthropic.
