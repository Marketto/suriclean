# «Fiato corto»: app e servizi che consumano troppo

Zona nuova di SuriClean, su tutte le piattaforme: trova le app, i processi e i servizi che mangiano CPU o memoria e permette di chiuderli, forzarne la chiusura, fermarli o non farli più partire da soli.
Decisioni del proprietario (12/12/2026): nome «Fiato corto», tutte le piattaforme insieme, con «Forza chiusura» e «Ferma servizio»; soglie basate sul tempo di utilizzo e sulla CPU, da un'analisi statistica.

## Perché

Un computer lento o che «si pianta» spesso non ha il disco pieno: qualcosa consuma CPU o memoria. Su Ubuntu, per esempio, systemd-oomd chiude da solo le app quando la memoria è sotto pressione («Visual Studio Code - Insiders sta usando troppa memoria ed è stata terminata»).
Casi tipici per chi programma:
- editor Electron, con i loro processi di aiuto;
- server di sviluppo e server MCP rimasti accesi;
- agenti che partono a ogni avvio.

## Le soglie: come sono state scelte

Una soglia fissa («più del 50 %») sbaglia in due modi:
- segnala i picchi brevi e normali, come un'app che si apre;
- ignora un processo che consuma poco alla volta ma sempre.

Per questo ogni processo si misura su **due scale di tempo**, e si confronta con **gli altri processi della stessa macchina**.

### 1. Le grandezze misurate

Per ogni processo:

| Simbolo | Cosa | Come |
|---|---|---|
| `E` | da quanto è acceso (secondi) | ora − avvio del processo |
| `T` | tempo CPU usato da quando è acceso | utente + sistema |
| `L` | **CPU media della sua vita** = `T / E` | % di un core |
| `W` | **CPU adesso**: media nella finestra di osservazione (20 s, due campioni) | % di un core |
| `M` | memoria vera | Mac `phys_footprint`, Linux PSS (`smaps_rollup`), Windows working set privato |
| `G` | crescita della memoria nella finestra | `M(fine) − M(inizio)` |

Le grandezze si sommano per app: tutti gli «Helper» di VS Code fanno una riga sola. `E` è quella del processo più vecchio del gruppo.

### 2. Riferimenti dei sistemi operativi (verificati)

- **Apple** dà ai processi un budget di CPU su una finestra di tempo. Un esempio documentato su iPhone: «60 % di CPU in 15 secondi»; oltre, il sistema registra un'eccezione `EXC_RESOURCE CPU`.
- **systemd-oomd** (Ubuntu) interviene quando la memoria resta sotto pressione:
  - per legge: oltre il 60 % per 30 s;
  - nella configurazione distribuita per le sessioni utente di Ubuntu: 50 % per 20 s.
  - Interviene anche quando lo swap usato supera il 90 %.
- **Windows** (Gestione attività) considera ad «alto impatto» all'avvio un'app che usa più di 1 s di CPU o più di 3 MB di disco.

Da qui le soglie assolute minime:
- 60 % di un core nella finestra, come il budget di Apple;
- 20 s di finestra, come oomd;
- pressione della memoria gialla dal 20 % e rossa dal 50–60 %.

### 3. Confronto statistico sulla macchina

La «normalità» cambia molto da un computer all'altro: un Mac Air del 2015 con 2 core non è una workstation con 16 core. Per questo un valore conta come anomalo **solo se è anomalo anche sulla stessa macchina**.

Sui gruppi dell'utente (esclusi quelli di sistema) si calcolano mediana e **MAD** (deviazione mediana assoluta), statistiche robuste che una sola app impazzita non sposta. Poi lo «z robusto»:

`z = (x − mediana) / (1,4826 · MAD)` — con `MAD` minimo 0,5 % per la CPU e 0,05 per la memoria (in scala log10).

Lo z si calcola per `W`, `L` e `log10(M)`. **z ≥ 3,5** è il limite classico di Iglewicz e Hoaglin per i valori anomali.

### 4. Le regole

| Etichetta | Regola |
|---|---|
| 🔥 **Brucia CPU** | (`W ≥ 60 %` **e** `L ≥ 20 %` **e** `E ≥ 120 s`) **oppure** (`L ≥ 50 %` **e** `E ≥ 10 min`) **oppure** (`z(W) ≥ 3,5` **e** `z(L) ≥ 3,5` **e** `W ≥ 30 %` **e** `E ≥ 120 s`) |
| 🐘 **Mangia memoria** | `M ≥ 10 % della RAM` **oppure** (`z(log M) ≥ 3,5` **e** `M ≥ 5 % della RAM`) |
| 📈 **Cresce** | `G ≥ 5 % di M` **e** `G ≥ 50 MB` nella finestra |
| 👻 **Dimenticato** | eseguibile di sviluppo (node, python, ruby, java, deno, bun, php, go, dotnet, docker…), `E ≥ 12 h`, senza finestra, **e** (genitore morto **oppure** in ascolto su una porta) |
| 🔁 **All'avvio** | elemento che parte da solo (agente, servizio, app di login) |
| 🛡️ **Di sistema** | del sistema o di un altro utente: solo spiegazione, nessuna azione |

Perché queste regole:
- La condizione su `L` evita i falsi allarmi dei picchi: un'app appena aperta ha `W` alto ma `E` piccolo e `L` basso.
- La seconda regola su `L` prende chi consuma poco alla volta ma da giorni.
- Le regole sullo z adattano tutto alla macchina.
- Il **tempo di utilizzo** compare in ogni riga: «accesa da 3 giorni, in media 35 % di un core».

### 5. In cima alla zona

- **Pressione della memoria**: verde, giallo, rosso.
  - Mac: `kern.memorystatus_vm_pressure_level` (1 normale, 2 attenzione, 4 critica).
  - Linux: `/proc/pressure/memory`, valore `some avg10` (≥ 20 giallo, ≥ 50 rosso).
  - Windows: memoria disponibile < 20 % giallo, < 10 % rosso.
- **Swap** usato.
- **Ultimo processo chiuso dal sistema** per mancanza di memoria, quando il sistema lo registra. Ubuntu: `journalctl -u systemd-oomd` e kernel OOM.

## Azioni

Sempre con conferma e mai preselezionate. Mai su processi di sistema, di altri utenti, né su SuriClean stesso. Quale processo o servizio colpire lo decide la parte nativa (Swift, Rust, Kotlin) da un registro per id, come per le pulizie: la pagina non può nominarne altri.

| Azione | Mac | Windows | Ubuntu | Android |
|---|---|---|---|---|
| **Chiudi** | `NSRunningApplication.terminate()` o SIGTERM | `taskkill /PID` (senza /F) | SIGTERM | — |
| **Forza chiusura** | `forceTerminate()` / SIGKILL, dopo avviso | `taskkill /F /PID` | SIGKILL | con Shizuku `am force-stop`, altrimenti apre la pagina dell'app |
| **Ferma servizio** | `launchctl bootout` (agente utente; demone con password) | `sc stop` (amministratore) | `systemctl --user stop`; di sistema con pkexec | — |
| **Non avviare più da solo** (reversibile) | `launchctl disable` + bootout; app di login | valore Run spostato in una chiave di riserva di SuriClean; servizio in avvio manuale | `.desktop` in `~/.config/autostart` con `Hidden=true`; `systemctl --user disable` | — |

## Android

Android non permette a un'app di vedere CPU e RAM delle altre.
- **Senza permessi speciali**: con l'accesso «Statistiche di utilizzo» (un interruttore), Suri elenca le app più usate e quelle attive in background di recente, con il pulsante che apre la pagina di sistema dell'app (Forza arresto, batteria).
- **Con Shizuku** (facoltativo): `dumpsys meminfo` e `top` per memoria e CPU, `am force-stop` per la forza chiusura.

## Come è stato fatto davvero (differenze dalla proposta)

- La regola sullo z per 🔥 chiede anche `E ≥ 120 s`. Su una macchina tranquilla, dove la MAD è al minimo, senza questo limite ogni app appena aperta e al lavoro supererebbe z 3,5. Sul Mac vale solo per i processi presenti in tutti e due i campioni.
- `L` di un'app = somma del tempo CPU dei suoi processi ÷ `E` del processo più vecchio.
- 👻 vale solo per le app dell'utente, perché i servizi di sistema hanno sempre il genitore 1.
- Windows: la memoria è il working set, perché `sysinfo` non dà quello privato. L'ultimo «memoria esaurita» viene dall'evento 2004.
- Mac: le app che partono all'accesso (Elementi di login) non si leggono: su macOS 12 servirebbe un permesso di System Events. 🔁 copre agenti e servizi launchd. «Ultimo processo chiuso dal sistema» c'è solo su Ubuntu e Windows.
- Android, con Shizuku: `top` su 20 s, `ps` per età e tempo CPU, `dumpsys meminfo` per la PSS.
- Prove:
  - Mac: `--breath-self-test` (33 controlli) e `--breath-live`;
  - PC: `cargo test` e `--breath-json`;
  - Android: `testReleaseUnitTest`.
  - Tutte girano nella CI.

## Dove sta nel codice

- **Mac**: `Core/Breath.swift` (misura, statistica, regole, self-test), `Core/LaunchItems.swift`, `Core/AppModel+Breath.swift`, `UI/BreathView.swift`; `CleanCategory.breath`.
- **PC**: `desktop/src-tauri/src/breath.rs` (sysinfo con la funzione `system`, `/proc`, Run, servizi), comandi `breath_sample` e `breath_act`; interfaccia in `desktop/ui/app.js`.
- **Android**: `BreathRules.kt` (regole pure, provate), `Breath.kt` e una scheda nella tana.
- **Testi**: `mac.breath.*`, `web.breath.*`, `and.breath.*`.
- **Privacy**: i nomi dei processi restano sul dispositivo; il testo legale li cita.

## Cosa non fa (di proposito)

- Non resta in sottofondo a sorvegliare: misura quando apri la zona.
- Non «libera la RAM» con trucchi come `purge`.

## Prove

Nei job della CI, su ogni piattaforma, un consumatore di CPU (`yes > /dev/null` o un ciclo) e un `node`/`python` in ascolto su una porta. La zona deve segnarli 🔥 e 👻, e la schermata finisce tra gli artefatti.

Le regole statistiche hanno prove senza interfaccia: Rust `cargo test`; per Swift una funzione pura che CI esegue con `--self-test`.
