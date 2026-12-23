# ForexFactory's ratings

Used by `src/service/forex_factory.rs` to give the news of the MetaTrader calendar ForexFactory's importance.

- `weeks.json`: 55 weeks (2019 to December 2026) of ForexFactory's own public weekly export
  (`nfs.faireconomy.media/ff_calendar_thisweek`), from the copies the Internet Archive kept. Each event:
  UTC milliseconds, currency, title, rating (1 low, 2 medium, 3 high), forecast, previous.
- `names.json`: `currency|country|name in MetaTrader (Italian)` to ForexFactory's titles; `@a-b` limits a
  title to those days of the month (flash and final releases share one name in MetaTrader).
