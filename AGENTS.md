# SuriClean — guida per agenti (Claude, Codex, Cursor, Copilot, Gemini…)

Pulizia del disco con la suricata Suri, per Mac (SwiftUI nativa, da macOS 12), Windows e Ubuntu (Tauri: Rust + interfaccia web) e Android. Rilascio da `main` con `.github/workflows/release.yml` (dmg, exe, deb, AppImage, apk); il sito su GitHub Pages è la pagina di download.
Lingua di lavoro: italiano semplice, tono conciso.

## Regole
- **Verifica, non indovinare**: prima si controlla (codice, CI, documentazione), altrimenti si dice «non verificato».
- **Mai cancellare file dell'utente senza conferma** nell'app: ogni pulizia mostra cosa toglie e si può annullare dove il sistema lo permette.
- **Testi**: ogni testo visibile è una chiave in `i18n/` (prefisso `mac.`, `and.`, `web.`, `site.`); si scrive in `i18n/src/<piattaforma>.it.json`, poi `python3 i18n/merge.py` e tutte le 48 lingue con gli stessi segnaposto `{0}` (`i18n/README.md`, `i18n/TRANSLATING.md`).
- **Testi legali**: fonte unica `legal.*` in `i18n/` (`legal/README.md`); `TERMS.md`, `PRIVACY.md`, `THIRD-PARTY.md` si rigenerano con `python3 scripts/legal-docs.py`; se cambiano, aggiorna `legal/VERSION` (si riaccetta).
- **Generati, mai a mano**: icone (`scripts/make-icon.py`, sorgenti in `scripts/icona-app/`), documenti legali, `i18n/it.json`. Il motore di Schiaccia PDF si scarica (`scripts/fetch-schiaccia.sh`), non si copia (`docs/SCHIACCIA.md`).
- **Mascotte Suri**: stessa geometria in SwiftUI (`Sources/SuriClean/UI/Meerkat.swift`) e in JS (`shared/suri.js`): si cambiano insieme.
- **Repo pubblico**: nessun dato personale o segreto; autore dei commit con l'indirizzo noreply di GitHub.
- **File di lavoro**: file temporanei, report, schermate e copie di prova li cancella a fine attività chi li ha creati (agente, skill, strumento, test), quando non servono più.

## Router
| Se la richiesta parla di… | Dove | Agente | Come si verifica |
|---|---|---|---|
| Mac: zone di pulizia, scansione, interfaccia | `Sources/SuriClean/Core/`, `Sources/SuriClean/UI/` | `Explore` per trovare | job mac di `release.yml` (build, avvio con schermata, modalità helper) |
| Windows e Ubuntu | `desktop/src-tauri/src/`, `desktop/ui/` | `Explore` per trovare | job desktop di `release.yml` |
| Android | `android/app/src/main/` | — | job android di `release.yml` |
| testi e lingue | `i18n/` | — | `python3 i18n/merge.py --strict` |
| privacy, condizioni, licenze di terzi | `legal/`, `i18n/src/legal.it.json` | — | `python3 scripts/legal-docs.py` senza differenze inattese |
| Suri, icone, musica | `shared/`, `Sources/SuriClean/UI/Meerkat.swift`, `scripts/make-icon.py` | — | icone rigenerate e controllate ritagliate a cerchio |
| sito di download | `site/index.html` | — | aprire la pagina in locale |

Cerca con `grep -n` e leggi solo le righe utili; non leggere `i18n/*.json` diversi da `it.json`/`en.json`.

## Mappa
```
Sources/SuriClean/   app Mac: Core/ (scansioni, pulizia, aggiornamenti, Schiaccia), UI/ (schermate, Suri), Audio/
desktop/             app Windows/Ubuntu: src-tauri/ (Rust), ui/ (HTML, CSS, JS)
android/             app Android
shared/              Suri, musica e traduzioni in JS, usati da desktop e sito
i18n/                48 lingue (fonte it.json da i18n/src/), merge.py
legal/               versione dei testi, componenti di terzi, licenze
scripts/             icone, documenti legali, dmg, licenze Rust, motore di Schiaccia
site/                pagina di download (GitHub Pages)
build.sh             compila l'app Mac in locale (serve macOS)
```
