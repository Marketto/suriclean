# «I golosi»: app e servizi che consumano troppo (progetto)

Stato: **proposta da approvare**. Niente è ancora implementato.

## Il problema

SuriClean oggi guarda solo il disco. Ma un computer lento o che «si pianta» spesso ha un altro problema: qualcosa mangia CPU o memoria.
Esempio reale su Ubuntu: «Visual Studio Code - Insiders sta usando troppa memoria ed è stata terminata» (avviso di systemd-oomd).

Casi tipici, soprattutto per chi programma:
- **editor ed Electron**: VS Code, Cursor, Slack, Teams. Le finestre di aiuto (estensioni, server dei linguaggi, renderer) da sole possono passare i GB;
- **processi dimenticati**: `node`/`python` di server di sviluppo, server MCP, `next dev`, `vite`, watcher, container Docker. Restano accesi dopo aver chiuso il terminale;
- **servizi all'avvio** che non servono: aggiornatori, agenti di app disinstallate, sincronizzazioni;
- **lavori di sistema temporanei** (Spotlight, Time Machine, aggiornamenti, indicizzazione). Pesano ma si fermano da soli: vanno spiegati, non toccati.

## Cosa fa (proposta)

Una nuova zona **«I golosi»** 🍩, accanto a quelle del disco.

1. **Suri osserva per 20 secondi** (si può allungare). Misura per ogni processo:
   - la CPU media del periodo;
   - la memoria vera: footprint su Mac, PSS su Linux, working set privato su Windows.
2. **Raggruppa per app**: tutti gli «Helper» di VS Code fanno una riga sola «VS Code», con le parti apribili.
3. **Mostra un riepilogo** con le stesse etichette delle altre zone:

| Etichetta | Quando |
|---|---|
| 🔥 Brucia CPU | più del 50 % di un core in media, senza essere l'app in primo piano |
| 🐘 Mangia memoria | più del 10 % della RAM, oppure più di 2 GB |
| 👻 Dimenticato | processo di sviluppo (node, python, java, ruby, docker…) avviato da più di 12 h, senza finestra né terminale (il genitore è morto) o in ascolto su una porta |
| 🔁 All'avvio | si accende da solo a ogni avvio (agente, servizio, app di login) |
| 🛡️ Di sistema | processo del sistema: solo spiegazione, nessun pulsante |

4. **In cima**: la pressione della memoria (verde, giallo, rosso), la memoria di scambio usata e, se c'è, l'ultimo processo chiuso dal sistema per mancanza di memoria (su Ubuntu: systemd-oomd).

## Azioni (sempre con conferma, come per i file)

| Azione | Come | Rischio |
|---|---|---|
| **Chiudi** | chiusura gentile: l'app può chiedere di salvare | basso |
| **Forza chiusura** | solo dopo «Chiudi», con avviso «i dati non salvati si perdono» | medio |
| **Non avviare più da solo** | disattiva l'agente o l'app di login; si può riattivare dalla stessa zona | basso, reversibile |
| **Ferma servizio** (di sistema) | con la password, una sola volta | medio, solo «da rivedere» |

Mai preselezionato niente. Mai toccati i processi di sistema, quelli di altri utenti, né SuriClean stesso.

## Per piattaforma

| | Misura | Avvio automatico | Limiti |
|---|---|---|---|
| **Mac** (da macOS 12) | `proc_pid_rusage` (libproc) per i processi dell'utente: tempo CPU e `phys_footprint`; `ps` per gli altri; pressione da `kern.memorystatus_vm_pressure_level`; porte con `lsof -iTCP -sTCP:LISTEN` | `~/Library/LaunchAgents` (senza password), `/Library/LaunchAgents` e `LaunchDaemons` (con password), app di login | gli «Elementi di login» di Ventura in poi si possono solo aprire nelle Impostazioni |
| **Ubuntu** | `sysinfo` (già usato dall'app) più `/proc/<pid>/smaps_rollup` per la PSS; per i servizi, i cgroup di systemd (`memory.current`, `cpu.stat`) | `~/.config/autostart`, `systemctl --user`, servizi di sistema (pkexec) | snap e flatpak raggruppati per app |
| **Windows** | `sysinfo` (working set privato, CPU) | chiavi Run (HKCU senza amministratore, HKLM con), cartella Esecuzione automatica, servizi | i servizi di sistema solo «da rivedere» |
| **Android** | Android non lascia vedere CPU e RAM delle altre app | — | solo un rimando: le app più usate in background (Statistiche di utilizzo) con il pulsante per aprirne la pagina di sistema. Con Shizuku: `dumpsys meminfo` (facoltativo) |

## Come si inserisce nel codice

- **Mac**: `Core/Resources.swift` (misura e raggruppamento), `Core/LaunchItems.swift` (avvio automatico), `UI/ResourcesView.swift`; nuova `CleanCategory.gluttons` con una sua schermata, perché le azioni non sono «sposta nel Cestino».
- **PC**: `desktop/src-tauri/src/resources.rs` con il comando `sample_processes(seconds)`. La funzione `system` di `sysinfo` si accende in `Cargo.toml`: la licenza è già nell'elenco di terzi. Le azioni hanno un registro per id come le pulizie (`issued`): la pagina non può chiedere di chiudere un pid qualunque.
- **Android**: una scheda nella tana, niente zona nuova.
- **Testi**: chiavi `mac.res.*`, `web.res.*` e `and.res.*` in 48 lingue.
- **Privacy**: i nomi dei processi restano sul dispositivo come tutto il resto, quindi la privacy non cambia. Va solo aggiunta una riga che li cita.

## Cosa non fa (di proposito)

- **Non resta acceso in sottofondo** a sorvegliare: misura quando lo apri. Un controllo continuo consumerebbe a sua volta, e sarebbe un'app diversa.
- **Non «libera la RAM»** con trucchi tipo `purge`: la memoria libera sprecata non aiuta, e Suri lo spiega.

## Da decidere

1. Il nome della zona: «I golosi» 🍩, «Chi consuma», «Fiato corto».
2. Le piattaforme: tutte insieme, oppure prima Mac e Ubuntu.
3. Se «Forza chiusura» e «Ferma servizio» ci devono essere, o basta «Chiudi» con «Non avviare più da solo».
4. Le soglie della tabella sopra (50 % CPU, 10 % RAM o 2 GB, 12 h).

## Prove

- Mac: un processo di prova (`yes > /dev/null` e un `node` in ascolto) nel job mac della CI deve comparire come 🔥 e 👻. La schermata finisce tra gli artefatti.
- Ubuntu e Windows: lo stesso nei job desktop.
- Un'azione su un processo di sistema o di un altro utente deve essere rifiutata dalla parte Rust o Swift, non solo nascosta.
