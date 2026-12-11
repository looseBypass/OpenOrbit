# OpenOrbit

**Un Dynamic Island vibecodato per Windows — recuperato, spogliato e trascinato alla luce.**

Questo è il backend Rust/Tauri 2 di `orbit.exe` v1.5.0, ricostruito partendo dai rottami. L'originale l'ha sfornato `ImApon877/orbit`. La config dell'auto-updater è stata rimossa. 

**Leggilo prima di avviarlo.** Qui non c'è un elenco di bug: c'è la descrizione dell'architettura. E l'architettura *è* il problema.

---

## La versione da 30 secondi

Orbit è una pillola fluttuante che mostra la musica, la batteria, le notifiche e la CPU, più un bottone che apre ChatGPT in una webview. Sotto il cofano ci sono una ventina di moduli Rust tenuti insieme con lo sputo e:

- **Oltre 8 loop infiniti con `std::thread::sleep`** che girano per sempre, in parallelo, senza cancellazione, senza spegnimento e senza sapere che gli altri sette esistono
- Uno stack async (`tokio`, `futures-util`, `crossbeam-channel`) importato **puramente come arredamento**
- Scritture nel registro di Windows con `KEY_ALL_ACCESS` per zittire i tuoi banner di notifica *a livello di sistema*
- Rilevamento Bluetooth **facendo substring matching su stringhe italiane, inglesi e cinesi** dentro una chiave di registro
- COM reinizializzato a **ogni singola lettura di luminosità**, come se fosse la prima volta, ogni volta
- Un client Discord IPC scritto a mano che spara **header grezzi a 8 byte little-endian su una named pipe**
- Italiano hardcoded dentro il sorgente Rust, perché la localizzazione è un problema di qualcun-altro-futuro
- `Mutex` su tutto e `.expect()` su ogni lock, così **un panic solo ammazza l'app intera** e un hook custom garantisce che tu non lo venga mai a sapere

Funziona. Ed è questa la parte davvero inquietante.

---

## Come è stato effettivamente costruito

### 1. Zuppa di polling — otto orologi, zero coordinamento

Il progetto importa `tokio` e poi non lo usa. Al suo posto, `lib.rs`, `monitor.rs`, `media.rs`, `notifications.rs`, `battery.rs`, `bluetooth.rs` e `discord.rs` si spawnano ognuno il proprio thread di sistema che fa esattamente la stessa cosa:

```rust
loop {
    // fai una cosa
    std::thread::sleep(Duration::from_millis(N));
}
```

I tick, presi pari pari dal sorgente:

| Intervallo | Cosa fa |
| --- | --- |
| **250 ms** | Fa girare la macchina a stati dei timer |
| **1000 ms** | Riconcilia le hotkey globali *e* forza la riapparizione della finestra island |
| **2 s** | Polla le notifiche |
| **5 s** | Polla Discord via IPC |
| **10 s** | Polla il Bluetooth |

Cinque metronomi indipendenti, nessun orologio condiviso, nessun token di spegnimento, nessun `JoinHandle` che qualcuno si degni di joinare. Girano finché il processo non muore, e il processo che muore *è* il meccanismo di spegnimento.

Il loop da 1 secondo che riasserisce la visibilità della finestra è la confessione più rumorosa del repo. Invece di iscriversi all'evento di hide, **la ri-mostra ogni secondo, per sempre**, nel caso qualcosa l'abbia nascosta. Non è gestione dello stato, è un tic nervoso.

**Costo per te:** ~240 risvegli al minuto solo dal loop veloce, su un portatile, che l'isola sia a schermo o meno. Su un desktop è rumore. A batteria è rumore misurabile e inutile.

---

### 2. L'"AI Hub" è una webview con un URL e un sogno

`src/ai.rs` apre una finestra frameless `420x640` puntata a `chatgpt.com`, `claude.ai/new` o `gemini.google.com/app`.

Tutto qui. Questo è l'hub.

Il reload è un'iniezione di JavaScript:

```rust
window.eval("window.location.reload()")
```

"Apri app desktop" fa una shell out al sistema:

```
cmd /C start "" ChatGPT
cmd /C start "" Claude
```

Nessuna API key, nessun SDK, nessuna integrazione nativa, nessun fallback se un sito blocca le webview embedded. È una scheda del browser con una cornice addosso, e crepa nel momento esatto in cui una di quelle tre aziende tocca il frontend o la policy sui bot.

---

### 3. Ti mette le mani nel registro per far tacere Windows

`src/notifications.rs` → `apply_banner_policy()` apre:

```
HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<app_id>
```

con **`KEY_ALL_ACCESS`** — lettura, scrittura e possesso totale — per settare esattamente un DWORD a `0`.

`KEY_ALL_ACCESS` per scrivere un valore è l'equivalente di smontare il volante per cambiare una gomma. E l'effetto non è circoscritto a Orbit: **zittisce i banner di quell'app per tutto Windows.** Disinstalli Orbit senza ripulire e quelle app restano mute, senza causa visibile e senza soluzione ovvia.

---

### 4. Rilevamento hardware a intuito e substring matching

**Bluetooth (`src/bluetooth.rs`)** scava direttamente in `HKLM\SYSTEM\CurrentControlSet\Enum\BTHENUM\Dev` e indovina cosa *è* un dispositivo controllando se il suo nome contiene una di queste:

```
"headphone", "cuffie", "耳机"
"mouse", "topo"
"tastiera"
```

Tre lingue, scelte a mano, in un `Vec`. Nessuna device-class API, nessun `BluetoothDevice.Class`, nessun UUID di profilo. Se un produttore non usa per caso una di queste parole, il dispositivo è "sconosciuto". Se un mouse si chiama "topo" per caso, è un mouse per coincidenza. Se è chiamato in modo da sembrare sia cuffie che mouse, decide l'ordine degli `if` — e quello è il design.

Poi c'è `bt_scan`. Non scansiona. Spawna un thread che **dorme per 10 secondi** e spegne lo spinner. L'animazione di caricamento è *a tempo*, non *misurata*: l'app "finisce" di scansionare a orario, trovando qualcosa o meno.

**Luminosità (`src/brightness.rs`)** chiama `COMLibrary::new()` e apre una connessione `ROOT\WMI` nuova di pacca a **ogni singola lettura e ogni singola scrittura**, poi costruisce le query WQL per interpolazione di stringhe. Reinizializzare COM a ogni chiamata è come reinstallare il driver ogni volta che sfiori la rotella. I monitor esterni vengono ignorati in silenzio e il display è hardcoded a `"Display integrato"`.

---

### 5. Italiano saldato dentro il binario

Nessun layer di localizzazione. Nessuna crate `i18n`. Le stringhe vivono inline nel Rust:

- Menu tray (`src/lib.rs`): `"Apri Orbit"`, `"Impostazioni…"`, `"Mostra / nascondi isola"`, `"Cerca aggiornamenti…"`, `"Esci da Orbit"`
- Etichetta luminosità (`src/brightness.rs`): `"Display integrato"`
- Updater (`src/updater.rs`): `"Aggiornamenti non disponibili in questa versione."`

Uno che parla inglese si becca un menu tray in italiano, un messaggio d'errore in italiano e nessun modo per farci niente. L'app è stata costruita per una persona sola e poi pubblicata.

---

### 6. Discord IPC, scritto a mano in byte grezzi

`src/discord.rs` sonda `\\.\pipe\discord-ipc-0` fino a `-9` a mano, impacchetta **header grezzi a 8 byte little-endian con prefisso di lunghezza** manualmente, e sbatte la tua musica in riproduzione addosso a Discord ogni 5 secondi.

Nessuna crate, nessuna astrazione del protocollo, nessuna logica di riconnessione degna di questo nome. Discord aggiorna l'handshake della pipe e questo modulo diventa un cadavere. Non c'è nemmeno negoziazione di versione, quindi non riesce a fallire in modo informativo: smette e basta.

---

### 7. Mutex ovunque, panic qualunque

Ogni stato gestito è uno `std::sync::Mutex` e ogni accesso è:

```rust
state.lock().expect("poisoned ...")
```

Quindi: un panic in uno degli otto thread worker **avvelena il lock**, e poi ogni altro thread che tocca quello stato va in panic al tick successivo. Fallimento a cascata by design.

E `src/panic.rs` installa un hook custom che scrive il panic su disco invece di farlo emergere. Così l'app non crasha in modo visibile — **smette semplicemente di aggiornarsi**, e il file di log è l'unico testimone. Da fuori, Orbit è "diventata silenziosa". Il modello mentale dell'utente è "bug", non "otto thread sono morti e lo stato è avvelenato".

---

## Gravità, a colpo d'occhio

| Area | Verdetto |
| --- | --- |
| Modello di threading | **Pessimo.** Cinque orologi scoordinati, nessuno spegnimento |
| Uso dell'async | **Teatro.** Le dipendenze ci sono, non si usano |
| Registro | **Spericolato.** `KEY_ALL_ACCESS`, effetti globali, zero pulizia |
| Bluetooth | **Comico.** Substring matching in tre lingue |
| Luminosità | **Sprecone.** Re-init di COM per chiamata, un solo tipo di display |
| Notifiche | **Invasivo.** Mute di sistema spacciato per feature dell'app |
| Discord | **Fragile.** Byte impacchettati a mano, nessuna negoziazione di versione |
| Gestione errori | **Nascosta.** Lock avvelenati + hook panic silenzioso |
| Localizzazione | **Assente.** Italiano dentro il binario |
| Updater | **Rimosso.** Nessun auto-update, nessun endpoint, nessuna pubkey |

---

## Mappa dei moduli

| File | Cosa fa |
| --- | --- |
| `src/lib.rs` | Cablaggio dell'app, plugin Tauri, menu tray, registrazione comandi, spawner di thread |
| `src/island.rs` | Controller della webview `"island"` trasparente e always-on-top |
| `src/main_window.rs` | Ciclo di vita della dashboard, quit/restart, stato delle shortcut |
| `src/ai.rs` | Wrapper webview per ChatGPT / Claude / Gemini |
| `src/media.rs` | Bridge WinRT `GlobalSystemMediaTransportControls` |
| `src/lyrics.rs` | Fetcher di testi LRC sincronizzati da LRCLIB (`lrclib.net/api`), cache da 32 voci |
| `src/notifications.rs` | WinRT `UserNotificationListener` + trucco del registro sui banner |
| `src/bluetooth.rs` | Toggle radio WinRT + dispositivi accoppiati raschiati dal registro |
| `src/brightness.rs` | Controllo WMI `WmiMonitorBrightness`, solo display interni |
| `src/monitor.rs` | Campionamento CPU/RAM/disk/network con `sysinfo` + zone termiche WMI |
| `src/battery.rs` | Watcher dello stato batteria |
| `src/discord.rs` | Bridge Rich Presence via named pipe grezza |
| `src/timers.rs` | Macchina a stati dei timer, tickata a 250 ms |
| `src/audio.rs` / `src/app_volume.rs` | Audio di Windows / volume per-app |
| `src/settings.rs` / `src/storage.rs` | Persistenza JSON |
| `src/updater.rs` | Comandi updater Tauri (endpoint e pubkey rimossi da `tauri.conf.json`) |
| `src/logging.rs` / `src/panic.rs` | Logger su file e hook panic silenzioso |

---

## Cosa significa per te

- **Funzionerà** sulla macchina su cui è stato costruito.
- **Scriverà nel tuo registro** in modi che sopravvivono alla disinstallazione.
- **Brucerà risvegli** che l'isola sia visibile o no.
- **Fallirà in silenzio** — i panic vanno in un file di log, mai in un dialog.
- **Resisterà a ogni tentativo di estenderla**, perché ogni integrazione è una raschiata, una shell out, una stringa hardcoded o un frame costruito a mano.

## Glossario, per chi non se ne intende di programmazzione (tipo Jacopo Aponello)

- **Loop di polling** — chiedere "è pronto?" a timer invece di essere avvisati. Accettabile a 1 Hz, imbarazzante a 4 Hz in cinque posti diversi.
- **Mutex / avvelenato** — un lock che impedisce a due thread di collidere. "Avvelenato" significa che un thread è morto tenendolo, quindi nessuno può più fidarsi dei dati dentro.
- **`KEY_ALL_ACCESS`** — chiedere al registro il controllo totale quando ti serve un valore.
- **WMI / WinRT** — le API ufficiali di Windows per hardware e sistema. Qui vengono usate entrambe, poi aggirate ovunque diano un minimo fastidio.
- **`expect()`** — scarta l'errore o muori con un messaggio. Qui viene usato al posto di gestirlo.
- **Named pipe** — un flusso di byte tra processi locali. L'IPC di Discord ci si basa sopra, e questo repo la parla a mano.

---

**In poche parole:** un'idea legittimamente buona, costruita di fretta saldando scraper, `cmd /C` e modifiche al registro a una webview — con la rifinitura di una demo da hackathon e l'integrità strutturale della stessa. Non è scritta con cattiveria. È solo non *ingegnerizzata*, e questo README esiste perché tu abbia il diritto di sapere quali pezzi ti morderanno prima che lo facciano.