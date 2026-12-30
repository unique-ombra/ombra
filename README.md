<p align="center"><img src="docs/ombra/ombra.png" width="112" alt="Icona di Ombra"></p>

# Ombra

Grafici, disegni, alert, indicatori Pine e replay, con i prezzi del tuo MetaTrader 5.

## [⬇ Scarica Ombra.exe](https://github.com/unique-ombra/ombra/releases/latest/download/Ombra.exe)

Serve Windows 10 o 11 a 64 bit. Non serve un account GitHub.

---

## [⬇ Scarica Ombra per Mac](https://github.com/unique-ombra/ombra/releases/latest/download/Ombra.dmg)

Serve macOS 14 o successivo. Va bene sia sui Mac con chip Apple (M1 o successivo) sia su quelli Intel.

1. Apri `Ombra.dmg` e trascina **Ombra** sulla cartella **Applicazioni**.
2. Apri Ombra. Il Mac dice che non può verificarla, perché non ha una firma a pagamento: premi **Fine**.
3. Vai in **Impostazioni di Sistema > Privacy e sicurezza**, scorri in basso e premi **Apri comunque**, solo se ti fidi di chi ti ha dato il link. Serve una volta sola.

4. **Scrivi i tre dati del conto** (numero, password e server) nella finestra che si apre e premi **Connect**. Se li hai in un messaggio, copialo e incollalo.

Al resto pensa Ombra: scarica MetaTrader 5 (circa 500 MB) se non c'è, lo installa, entra nel conto e riceve i prezzi. La prima volta ci vogliono alcuni minuti: durante l'installazione MetaTrader può aprire una sua finestra, lasciala fare. Dopo, MetaTrader si apre e si chiude insieme a Ombra. La finestra dei tre dati si ritrova in **Settings > Data Sources > Connect MetaTrader 5**.

---

## Come si comincia su Windows

Tieni pronti i tre dati del conto demo: **numero, password e server**. Te li dà chi ti ha passato questa pagina. Non scriverli mai qui su GitHub.

1. **Scarica** [Ombra.exe](https://github.com/unique-ombra/ombra/releases/latest/download/Ombra.exe).
2. **Aprilo.** Windows può dire "PC protetto da Windows", perché l'app non ha una firma a pagamento: premi **Ulteriori informazioni > Esegui comunque** solo se ti fidi di chi ti ha dato il link.
3. **Scrivi i tre dati del conto** nella finestra che si apre e premi **Connect**. Se li hai in un messaggio, copialo e incollalo: i campi si riempiono da soli.

Al resto pensa Ombra: installa MetaTrader 5 se non c'è, entra nel conto e riceve i prezzi. Quando Windows chiede il permesso di installare, premi **Sì**. Ci vogliono alcuni minuti.

Ombra si mette da sola al suo posto e crea un'icona sul desktop: dalla volta dopo apri quella. MetaTrader 5 resta ridotto nella barra in basso: lascialo aperto, i prezzi arrivano da lì. Ombra lo usa solo per leggere i dati: non apre e non chiude operazioni.

## Cosa puoi fare

- **Aggiungere una coppia**: scrivi il nome nella ricerca, per esempio `EURJPY`, e scegli quella di MetaTrader 5.
- **Scaricare gli anni vecchi**: nel calendario del replay premi l'icona di download accanto all'anno. Arrivano le candele da 5 minuti in su, fin dove le ha il broker.
- **Restare aggiornato**: quando c'è una versione nuova compare un pulsante in alto. Premilo e riavvia: grafici e disegni restano.

---

## Se qualcosa non va

| Cosa vedi | Cosa fare |
|---|---|
| **L'antivirus segnala un virus** | Fermati e avvisa chi ti ha dato l'app. |
| **Il numero o la password non sono giusti** | Ricontrollali e riprova. Copia e incolla evita gli errori. |
| **Ombra chiede di chiudere MetaTrader 5** | Era già aperto. Chiudilo: Ombra lo riapre da sola. |
| **Hai chiuso la finestra dei tre dati** | La ritrovi in **Settings > Data Sources > Connect MetaTrader 5**. |
| **L'installazione di MetaTrader 5 non riesce** | Fallo a mano: installa MetaTrader 5 dal sito del broker, aprilo, scegli **File > Accedi al conto di trading**, scrivi i tre dati e fai salvare la password. Poi chiudilo e riapri Ombra. |
| **Sei nel conto ma non arrivano prezzi** | Chiudi Ombra e MetaTrader 5, poi apri solo MetaTrader 5. Premi `Ctrl+N`, sotto **Expert Advisors** trascina **DegenViewFileBridge** su un grafico e premi **OK**. Lascia aperto MetaTrader 5 e apri Ombra. |
| **Le candele sono spostate di una o più ore** | L'orologio del tuo broker è diverso. Trascina **DegenViewFileBridge** su un grafico come sopra e, prima di premere OK, cambia `InpStandardHours`: sono le ore di anticipo del broker su UTC in inverno. |
| **Un anno non si scarica** | Il broker non ha candele da 5 minuti così vecchie. |
| **Ombra non si apre** | Manda a chi ti ha dato l'app il file `%APPDATA%\es.nico.degenview\startup.log`. |

## La tua password

La password del conto va solo a MetaTrader 5, sul tuo computer, che la conserva per rientrare da solo. Ombra non la salva e non la manda a nessuno: la scrive in un file che MetaTrader 5 legge all'avvio e lo cancella appena finito, al massimo dopo un minuto e mezzo. Se il computer si spegne nel mezzo, lo cancella alla prossima apertura.

## Licenza

Ombra è una versione modificata di [DegenView](https://github.com/degenview/degenview), copyright © 2026 Nico Oelgart e collaboratori. È software libero con licenza **GPL-3.0-only**, senza garanzia: vedi [LICENSE.md](LICENSE.md). I caratteri inclusi hanno licenze proprie: vedi [docs/licensing.md](docs/licensing.md). Il codice di questa versione è in questa pagina. Ombra non è collegata né approvata dagli autori di DegenView o da MetaQuotes.
