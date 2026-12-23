<p align="center"><img src="docs/ombra/ombra.png" width="112" alt="Icona di Ombra"></p>

# Ombra

Grafici, disegni, alert, indicatori Pine e replay, con i prezzi del tuo MetaTrader 5.

## La prima versione arriva a breve

Serve Windows 10 o 11 a 64 bit. Non servono account GitHub né installazioni.

---

## Guida: dal download al primo grafico

Ti servono i dati del conto demo: **numero, password e server**. Te li dà chi ti ha passato questa pagina. Non scriverli mai qui su GitHub.

### 1. Scarica ed estrai

1. Premi il link **Scarica Ombra per Windows** qui sopra.
2. Apri la cartella Download, tasto destro su `Ombra-Windows.zip` e scegli **Estrai tutto**.
3. Metti la cartella estratta dove vuoi tenerla, per esempio in Documenti. Non metterla in `C:\Programmi`: lì Ombra non riesce ad aggiornarsi.

> Non aprire i file da dentro lo zip: prima estraili.

### 2. Prepara MetaTrader 5

1. Installa MetaTrader 5 dal sito del broker del conto demo e aprilo.
2. Vai su **File > Accedi al conto di trading** (*Login to Trade Account*) e inserisci numero, password e server.
3. In basso a destra devono comparire dei numeri di traffico, non "Nessuna connessione".
4. Vai su **Strumenti > Opzioni > Grafici** (*Tools > Options > Charts*) e in **Max barre nel grafico** metti `150000`. Serve per avere lo storico lungo.
5. Chiudi MetaTrader 5.

### 3. Installa il ponte

Il ponte è un piccolo programma per MetaTrader che passa i prezzi a Ombra. Non apre e non chiude operazioni.

1. Nella cartella di Ombra fai doppio clic su **Installa ponte MT5.bat**.
2. Deve comparire **Fatto**. Premi un tasto per chiudere.

### 4. Accendi il ponte

1. Riapri MetaTrader 5.
2. Apri il **Navigatore** con `Ctrl+N`.
3. Sotto **Expert Advisors** trova **DegenViewFileBridge** e trascinalo su un grafico qualsiasi.
4. Premi **OK**. In alto a sinistra sul grafico compare la scritta `DegenViewFileBridge`.

Si fa una volta sola: MetaTrader se lo ricorda. **Algo Trading** può restare spento.

### 5. Apri Ombra

1. Fai doppio clic su **Ombra.exe**.
2. Il collegamento è automatico: non c'è nessun codice da copiare.
3. Cerca un simbolo, per esempio `EURUSD_PRO` o `GOLD_PRO`, e aprilo.

La prima volta lo storico arriva un simbolo alla volta: lascia aperti Ombra e MetaTrader e aspetta.

**Dalla volta dopo basta aprire Ombra.** MetaTrader si apre da solo, ridotto nella barra delle applicazioni. Lascialo aperto: i prezzi arrivano da lì.

---

## Se qualcosa non va

| Cosa vedi | Cosa fare |
|---|---|
| **"PC protetto da Windows"** | Ombra non ha una firma a pagamento, quindi Windows non ne riconosce l'autore. Se hai scaricato lo zip da questa pagina e ti fidi di chi te l'ha data: **Ulteriori informazioni > Esegui comunque**. Se l'antivirus segnala un virus, fermati e avvisa chi ti ha dato l'app. |
| **"MetaTrader 5 non trovato"** al passo 3 | Apri MetaTrader 5 almeno una volta, chiudilo e riprova. |
| **Il ponte non c'è nel Navigatore** | Tasto destro su Expert Advisors > **Aggiorna**, oppure riavvia MetaTrader. |
| **Nessun simbolo `_PRO` in Ombra** | Controlla che la scritta del ponte sia sul grafico e che MetaTrader sia connesso. |
| **Usi un altro broker** | I simboli che finiscono in `.pro` esistono solo su alcuni broker. Nelle impostazioni del ponte cambia l'elenco in `InpWatchlist`. |
| **Ombra non si apre** | Manda a chi ti ha dato l'app il file `%APPDATA%\es.nico.degenview\startup.log`. |

## Aggiornamenti

Ombra controlla da sola se c'è una versione nuova. Quando c'è, in alto nella finestra compare un pulsante: premilo, poi riavvia. Grafici, disegni e impostazioni restano.

Ogni aggiornamento è firmato: Ombra rifiuta quelli che non vengono da questo progetto.

## Licenza

Ombra è una versione modificata di [DegenView](https://github.com/degenview/degenview), copyright © 2026 Nico Oelgart e collaboratori. È software libero con licenza **GPL-3.0-only**, senza garanzia: vedi [LICENSE.md](LICENSE.md). I caratteri inclusi hanno licenze proprie: vedi [docs/licensing.md](docs/licensing.md). Il codice di questa versione è in questa pagina. Ombra non è collegata né approvata dagli autori di DegenView o da MetaQuotes.
