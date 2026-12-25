//+------------------------------------------------------------------+
//| DegenViewFileBridge.mq5                                          |
//| Writes this terminal's candles as push-API requests into         |
//| MQL5\Files\<InpFolder>. A helper on this computer sends them to  |
//| the app.   No WebRequest, no trading functions.                  |
//| Based on DegenViewBridge.mq5 (GPL-3.0-only).                     |
//+------------------------------------------------------------------+
#property copyright "DegenView (adapted)"
#property version   "2.42"
#property description "Writes candles for DegenView into MQL5\\Files. Uses no trading functions."

enum ENUM_DAYLIGHT
  {
   DAYLIGHT_US   = 0,  // US daylight saving
   DAYLIGHT_EU   = 1,  // European daylight saving
   DAYLIGHT_NONE = 2   // None
  };

input string          InpFolder        = "degenview_outbox"; // Folder under MQL5\Files
input double          InpStandardHours = 1.0;   // Server clock: hours ahead of UTC outside daylight saving
input ENUM_DAYLIGHT   InpDaylight      = DAYLIGHT_EU; // Server clock: which daylight saving it follows
// Only the symbols of the DegenView watchlists (17/12/2026). The inputs have new names so that a
// recompile does not keep the old values (all of Market Watch and whole PRO folders, 92 symbols).
input string          InpWatchlist     = "GOLD.pro,SILVER.pro,EURUSD.pro,GBPUSD.pro,AUDUSD.pro,USDJPY.pro,USDCHF.pro,EURGBP.pro,DE30.pro,US30.pro,US100.pro,OILWTI.pro,EURCHF.pro"; // Symbols, comma separated (empty: Market Watch)
input string          InpAlsoFolders   = "";    // Also every symbol in these folders (; separated), e.g. PRO\\FX\\
input string          InpExclude       = "GBPGBX,GBXUSD";    // Never send these
input int             InpHistoryBars   = 50000; // M1 bars of history sent the first time
input string          InpPrefix        = "";    // Put in front of every code
input int             InpLiveMs        = 100;   // Milliseconds between live polls (a symbol without a new tick costs one lookup)
input string          InpFirst         = "GOLD.pro,SILVER.pro,EURUSD.pro,GBPUSD.pro,AUDUSD.pro,USDJPY.pro,USDCHF.pro,DE30.pro,US30.pro,US100.pro,OILWTI.pro,EURGBP.pro,EURJPY.pro,GBPJPY.pro,USDCAD.pro,NZDUSD.pro,EURCHF.pro"; // Older history for these first (the watchlist)
input bool            InpHelper        = false; // Set by the bridge itself on the chart of its helper

#define BATCH_BARS   2000
#define FIRST_BARS   1000
#define GAP_TAG      "DVFB_GAP_"
#define FIRST_TAG    "DVFB_PRIMA_"  // of a new symbol: the time of the first minute bar sent
#define QUICK_TAG    "DVFB_ANNO_"   // its last year of hours has been sent
#define QUICK_DAYS   400
#define OLDER_BARS   500    // of older history in one go: writing them takes a quarter of a second
#define OVERLAP_BARS 3

struct Series
  {
   string   broker;
   string   code;
   bool     synced;
   bool     have_sent;
   int      tries;
   int      bf_tries;
   int      quick_tries;
   long     m5_first;    // the broker's first date, 0 until it is known
   uint     tried_at;    // when its history was last asked for in vain
   bool     backfilled;
   int      digits;      // SYMBOL_DIGITS, read once: it is asked for every bar sent
   long     last_tick;   // SYMBOL_TIME_MSC at the last poll: no new tick, no new bar
   MqlRates last_sent;
  };

Series g_series[];
long   g_seq = 0;

//--- server clock -> UTC (same rules as DegenViewBridge)
int DaysInMonth(const int year, const int month)
  {
   int days[12] = {31,28,31,30,31,30,31,31,30,31,30,31};
   if(month == 2 && ((year % 4 == 0 && year % 100 != 0) || year % 400 == 0))
      return 29;
   return days[month - 1];
  }

datetime SundayOf(const int year, const int month, const int which)
  {
   MqlDateTime first;
   ZeroMemory(first);
   first.year = year;
   first.mon  = month;
   first.day  = 1;
   datetime start = StructToTime(first);
   TimeToStruct(start, first);
   int day = 1 + (7 - first.day_of_week) % 7;
   if(which < 0)
     {
      int last = DaysInMonth(year, month);
      while(day + 7 <= last)
         day += 7;
     }
   else
      day += 7 * (which - 1);
   return start + (datetime)((day - 1) * 86400);
  }

bool InDaylight(const datetime utc)
  {
   if(InpDaylight == DAYLIGHT_NONE)
      return false;
   MqlDateTime parts;
   TimeToStruct(utc, parts);
   datetime begin, end;
   if(InpDaylight == DAYLIGHT_US)
     {
      begin = SundayOf(parts.year, 3, 2) + 7 * 3600;
      end   = SundayOf(parts.year, 11, 1) + 6 * 3600;
     }
   else
     {
      begin = SundayOf(parts.year, 3, -1) + 3600;
      end   = SundayOf(parts.year, 10, -1) + 3600;
     }
   return utc >= begin && utc < end;
  }

long StandardSeconds() { return (long)MathRound(InpStandardHours * 3600.0); }
long OffsetAtUtc(const datetime utc) { return StandardSeconds() + (InDaylight(utc) ? 3600 : 0); }

// ToUtc answers the same offset for every minute of one server hour when the standard offset is
// whole hours (daylight saving starts and ends on whole UTC hours). History is sent in time order,
// so remembering the last hour spares the calendar work for almost every bar.
datetime ToUtc(const datetime server)
  {
   static long cached_hour = -1;
   static long cached_offset = 0;
   bool cacheable = (StandardSeconds() % 3600) == 0;
   long hour = (long)server / 3600;
   if(cacheable && hour == cached_hour)
      return (datetime)((long)server - cached_offset);
   datetime utc = ToUtcUncached(server);
   if(cacheable)
     {
      cached_hour = hour;
      cached_offset = (long)server - (long)utc;
     }
   return utc;
  }

datetime ToUtcUncached(const datetime server)
  {
   long standard = StandardSeconds();
   datetime utc = (datetime)((long)server - standard);
   if(OffsetAtUtc(utc) == standard)
      return utc;
   if(InpDaylight != DAYLIGHT_NONE)
     {
      utc = (datetime)((long)server - standard - 3600);
      if(OffsetAtUtc(utc) == standard + 3600)
         return utc;
     }
   return (datetime)((long)server - standard);
  }

//--- text helpers
string JsonText(const string text)
  {
   string out = "\"";
   for(int i = 0; i < StringLen(text); i++)
     {
      ushort c = StringGetCharacter(text, i);
      if(c == '"')       out += "\\\"";
      else if(c == '\\') out += "\\\\";
      else if(c < 32)    out += " ";
      else               out += ShortToString(c);
     }
   return out + "\"";
  }

string CodeFor(const string broker)
  {
   string code = "";
   bool gap = false;
   for(int i = 0; i < StringLen(broker); i++)
     {
      ushort c = StringGetCharacter(broker, i);
      bool keep = (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z');
      if(keep)
        {
         if(gap && code != "")
            code += "_";
         gap = false;
         code += ShortToString(c);
        }
      else
         gap = true;
     }
   code = InpPrefix + code;
   StringToUpper(code);
   if(StringLen(code) > 32)
      code = "";
   return code;
  }

//--- outbox: one request per file, written whole and then renamed
bool WriteRequest(const string method, const string path, const string body)
  {
   g_seq++;
   // Seconds since start-up time + a counter: names sort in the order they were written.
   static long started = 0;
   if(started == 0)
      started = (long)TimeGMT();
   string name = StringFormat("%011I64d_%010I64d", started, g_seq);
   string tmp = InpFolder + "\\" + name + ".tmp";
   string fin = InpFolder + "\\" + name + ".json";
   int h = FileOpen(tmp, FILE_WRITE | FILE_TXT, 0, CP_UTF8);
   if(h == INVALID_HANDLE)
     {
      Print("DegenViewFileBridge: cannot write ", tmp, " (error ", GetLastError(), ")");
      return false;
     }
   FileWriteString(h, "{\"method\":\"" + method + "\",\"path\":" + JsonText(path) + ",\"body\":" + body + "}");
   FileClose(h);
   if(!FileMove(tmp, 0, fin, FILE_REWRITE))
     {
      Print("DegenViewFileBridge: cannot rename ", tmp, " (error ", GetLastError(), ")");
      return false;
     }
   return true;
  }

// Appends one bar to `out` in place (StringAdd), instead of building and copying temporaries.
void AddObservation(string &out, const int digits, const MqlRates &bar)
  {
   StringAdd(out, "{\"time\":");
   StringAdd(out, IntegerToString((long)ToUtc(bar.time) * 1000));
   StringAdd(out, ",\"open\":");
   StringAdd(out, DoubleToString(bar.open, digits));
   StringAdd(out, ",\"high\":");
   StringAdd(out, DoubleToString(bar.high, digits));
   StringAdd(out, ",\"low\":");
   StringAdd(out, DoubleToString(bar.low, digits));
   StringAdd(out, ",\"close\":");
   StringAdd(out, DoubleToString(bar.close, digits));
   StringAdd(out, ",\"volume\":");
   StringAdd(out, IntegerToString(bar.tick_volume));
   StringAdd(out, "}");
  }

// Room for one batch: a bar is about 110 characters.
#define BATCH_CHARS (BATCH_BARS * 120)

bool SendBars(Series &series, const MqlRates &bars[], const int total)
  {
   for(int start = 0; start < total; start += BATCH_BARS)
     {
      int to = MathMin(start + BATCH_BARS, total);
      string body;
      StringReserve(body, (to - start) * 120 + 64);
      body = "{\"symbol\":\"" + series.code + "\",\"observations\":[";
      for(int i = start; i < to; i++)
        {
         if(i > start)
            StringAdd(body, ",");
         AddObservation(body, series.digits, bars[i]);
        }
      StringAdd(body, "]}");
      if(!WriteRequest("POST", "/v1/observations", body))
         return false;
     }
   if(total > 0)
     {
      series.last_sent = bars[total - 1];
      series.have_sent = true;
      GlobalVariableSet("DVFB_" + series.code, (double)series.last_sent.time);
     }
   return true;
  }

string Definition(const Series &series)
  {
   string description = SymbolInfoString(series.broker, SYMBOL_DESCRIPTION);
   string path = SymbolInfoString(series.broker, SYMBOL_PATH);
   StringToLower(path);
   int digits = (int)SymbolInfoInteger(series.broker, SYMBOL_DIGITS);
   double tick = SymbolInfoDouble(series.broker, SYMBOL_TRADE_TICK_SIZE);
   string currency = SymbolInfoString(series.broker, SYMBOL_CURRENCY_PROFIT);
   string name = (description == "") ? series.broker : description;
   string json = "{\"kind\":\"candles\",\"resolution\":\"1m\"" +
                 ",\"name\":" + JsonText(StringSubstr(name, 0, 80)) +
                 ",\"description\":" + JsonText(series.broker + " from MetaTrader 5 (OANDA TMS)") +
                 ",\"class\":\"price\"" +
                 ",\"calendar\":\"" + ((StringFind(path, "forex") == 0 || StringFind(path, "pro\\fx") == 0 || StringFind(path, "pro\\noble") == 0 || StringFind(path, "pro\\indices") == 0 || StringFind(path, "pro\\energy") == 0) ? "forex" : "continuous") + "\"" +
                 ",\"decimals\":" + IntegerToString(digits) +
                 ",\"has_volume\":true";
   if(tick > 0)
      json += ",\"min_tick\":" + DoubleToString(tick, digits);
   if(currency != "")
      json += ",\"currency\":" + JsonText(currency);
   return json + "}";
  }

// Asking for bars the terminal does not have makes this program wait for them, up to 45 seconds a
// time, and every price of every symbol with it. So nothing is asked for until the terminal says a
// symbol's bars are in. A chart of its own, closed again once they are, makes it fetch them.
struct Fetching
  {
   string   broker;
   long     chart;
   uint     since;
  };

Fetching g_fetching[];

bool IsLoaded(const string broker)
  {
   long synchronized = 0;
   bool loaded = SeriesInfoInteger(broker, PERIOD_M1, SERIES_SYNCHRONIZED, synchronized) && synchronized != 0;
   int at = -1;
   for(int i = 0; i < ArraySize(g_fetching); i++)
      if(g_fetching[i].broker == broker)
         at = i;
   if(loaded)
     {
      if(at >= 0)
        {
         ChartClose(g_fetching[at].chart);
         ArrayRemove(g_fetching, at, 1);
        }
      return true;
     }
   // Nothing in two minutes: its place goes to another, and it is tried again later.
   if(at >= 0 && GetTickCount() - g_fetching[at].since > 120000)
     {
      ChartClose(g_fetching[at].chart);
      ArrayRemove(g_fetching, at, 1);
      return false;
     }
   // A few at a time: each is a chart.
   if(at < 0 && ArraySize(g_fetching) < 3)
     {
      long chart = ChartOpen(broker, PERIOD_M1);
      if(chart > 0)
        {
         int k = ArraySize(g_fetching);
         ArrayResize(g_fetching, k + 1);
         g_fetching[k].broker = broker;
         g_fetching[k].chart = chart;
         g_fetching[k].since = GetTickCount();
        }
     }
   return false;
  }

void CloseFetching()
  {
   for(int i = 0; i < ArraySize(g_fetching); i++)
      ChartClose(g_fetching[i].chart);
   ArrayResize(g_fetching, 0);
  }

// Registers the series and writes the history DegenView is missing (as far as this EA knows).
bool Sync(Series &series)
  {
   if(!IsLoaded(series.broker))
      return false;
   MqlRates bars[];
   ArraySetAsSeries(bars, false);
   int got;
   string gv = "DVFB_" + series.code;
   // Only the newest bars go at once, so that the chart shows at once: writing weeks of minutes takes
   // half a minute, in which no price of any symbol would move. The rest is older history, sent in
   // small pieces: all of it for a symbol sent for the first time, else what was missed.
   if(GlobalVariableCheck(gv))
     {
      datetime from = (datetime)GlobalVariableGet(gv) - OVERLAP_BARS * 60;
      got = CopyRates(series.broker, PERIOD_M1, from, TimeTradeServer() + 2 * 86400, bars);
      if(got > FIRST_BARS && series.backfilled)
        {
         GlobalVariableSet(GAP_TAG + series.code, (double)from);
         series.backfilled = false;
        }
      if(got > FIRST_BARS)
         got = CopyRates(series.broker, PERIOD_M1, 0, FIRST_BARS, bars);
     }
   else
      got = CopyRates(series.broker, PERIOD_M1, 0, MathMin(FIRST_BARS, InpHistoryBars), bars);
   if(got <= 0)
      return false;   // history not loaded yet: try again on the next timer
   if(!WriteRequest("PUT", "/v1/symbols/" + series.code, Definition(series)))
      return false;
   PrintFormat("DegenViewFileBridge: %s -> CUSTOM:%s, %d bars", series.broker, series.code, got);
   bool is_new = !GlobalVariableCheck(gv);
   if(!SendBars(series, bars, got))
      return false;
   if(is_new)
      GlobalVariableSet(FIRST_TAG + series.code, (double)bars[0].time);
   series.synced = true;
   return true;
  }

void Poll(Series &series)
  {
   // A bar changes only with a tick: no new tick since the last poll, nothing to copy or send.
   long tick = SymbolInfoInteger(series.broker, SYMBOL_TIME_MSC);
   if(tick != 0 && tick == series.last_tick)
      return;
   series.last_tick = tick;
   MqlRates bars[];
   ArraySetAsSeries(bars, false);
   int got = CopyRates(series.broker, PERIOD_M1, series.last_sent.time, TimeTradeServer() + 2 * 86400, bars);
   if(got <= 0)
      return;
   if(got == 1)
     {
      MqlRates a = bars[0];
      MqlRates b = series.last_sent;
      if(a.time == b.time && a.open == b.open && a.high == b.high && a.low == b.low &&
         a.close == b.close && a.tick_volume == b.tick_volume)
         return;
     }
   SendBars(series, bars, got);
  }

//--- the stretches sent as 5-minute bars, kept in a file: CODE|from|to, server time
#define FINE_FILE "ombra_m5.txt"

struct Fine
  {
   string   code;
   datetime from;
   datetime to;
  };

Fine g_fine[];

bool IsFine(const string code, const datetime time)
  {
   for(int i = 0; i < ArraySize(g_fine); i++)
      if(time >= g_fine[i].from && time < g_fine[i].to && g_fine[i].code == code)
         return true;
   return false;
  }

void LoadFine()
  {
   string lines[];
   int n = ReadLines(FINE_FILE, lines);
   ArrayResize(g_fine, 0);
   for(int i = 0; i < n; i++)
     {
      string part[];
      if(StringSplit(lines[i], '|', part) == 3)
         KeepFine(part[0], (datetime)StringToInteger(part[1]), (datetime)StringToInteger(part[2]));
     }
  }

void KeepFine(const string code, const datetime from, const datetime to)
  {
   for(int i = 0; i < ArraySize(g_fine); i++)
      if(g_fine[i].code == code && from <= g_fine[i].to && to >= g_fine[i].from)
        {
         g_fine[i].from = (datetime)MathMin((long)from, (long)g_fine[i].from);
         g_fine[i].to = (datetime)MathMax((long)to, (long)g_fine[i].to);
         return;
        }
   int k = ArraySize(g_fine);
   ArrayResize(g_fine, k + 1);
   g_fine[k].code = code;
   g_fine[k].from = from;
   g_fine[k].to = to;
  }

void SaveFine()
  {
   string out = "";
   for(int i = 0; i < ArraySize(g_fine); i++)
      out += g_fine[i].code + "|" + IntegerToString((long)g_fine[i].from) + "|" + IntegerToString((long)g_fine[i].to) + "\r\n";
   WriteWhole(FINE_FILE, out);
  }

//--- older history, sent once per symbol: 1-minute bars for the last BF_M1_DAYS days,
//--- 15-minute bars before that back to BF_H1_FROM (or as far as the broker has them), hourly
//--- bars only before the broker's first 15-minute bar. DegenView folds each bar into whatever
//--- timeframe the chart shows, so M15 and up are complete wherever the broker has M15.
//--- A 15-minute bar has the same time as the hourly bar an older pass (DVFB_BF1_) sent for its
//--- hour and replaces it; the hour's other three quarters are added: no hourly bar is left
//--- under the quarters.
#define BF_M1_DAYS   80
#define BF_H1_FROM   D'2015.01.01 00:00'
#define BF_TAG       "DVFB_BF3_"

// Sends `bars[from..]` older than `to`, at most `batches` batches, without touching the live
// position. Answers the index to go on from (`total` once everything is sent), or -1 if a file
// could not be written.
int SendOlder(const Series &series, const MqlRates &bars[], const int total, const int from,
              const datetime to, const int batches, const bool longer = false)
  {
   string head = "{\"symbol\":\"" + series.code + "\",\"observations\":[";
   string body;
   StringReserve(body, BATCH_CHARS + 64);
   body = head;
   int in_batch = 0;
   int sent = 0;
   for(int i = from; i < total; i++)
     {
      if(bars[i].time >= to)
         break;
      // A longer bar has the time of the first short one it covers and would replace it.
      if(longer && IsFine(series.code, bars[i].time))
         continue;
      if(in_batch > 0)
         StringAdd(body, ",");
      AddObservation(body, series.digits, bars[i]);
      in_batch++;
      if(in_batch == (longer || batches == 1 ? OLDER_BARS : BATCH_BARS))
        {
         StringAdd(body, "]}");
         if(!WriteRequest("POST", "/v1/observations", body))
            return -1;
         body = head;
         in_batch = 0;
         sent++;
         if(sent == batches && i + 1 < total)
            return i + 1;
        }
     }
   if(in_batch > 0)
     {
      StringAdd(body, "]}");
      if(!WriteRequest("POST", "/v1/observations", body))
         return -1;
     }
   return total;
  }

//+------------------------------------------------------------------+
//| The helper. Bars the terminal does not have are waited for, up to |
//| 45 seconds a time, by the program that asks for them, and no      |
//| price moves meanwhile. So a second copy of this program, on a     |
//| chart of its own, asks first and waits; then the bars are here    |
//| and the bridge copies them at once.                               |
//+------------------------------------------------------------------+
#define HELPER_NAME   "ombra aiuto"
#define HELPER_FILE   "ombra_aiuto.txt"
#define HELPER_TPL    "ombra_aiuto.tpl"
#define HELPER_DONE   "DVFB_AIUTO_FATTO"
#define HELPER_ALIVE  "DVFB_AIUTO_VIVO"
#define BRIDGE_ALIVE  "DVFB_PONTE_VIVO"

string g_asked_key = "";
long   g_asked_id = 0;
uint   g_asked_at = 0;
uint   g_helper_opened = 0;
long   g_helper_chart = 0;

bool IsAlive(const string name)
  {
   return GlobalVariableCheck(name) && MathAbs((double)TimeLocal() - GlobalVariableGet(name)) < 90;
  }

// On `broker`, whose bars are here. The bridge's own chart may be of a symbol without history (OANDA
// TMS' plain EURUSD in a new terminal): a chart of it opens, but no program starts on it.
void OpenHelper(const string broker)
  {
   if(IsAlive(HELPER_ALIVE) || (g_helper_opened != 0 && GetTickCount() - g_helper_opened < 60000))
      return;
   g_helper_opened = (uint)MathMax(1, GetTickCount());
   int h = FileOpen(HELPER_TPL, FILE_WRITE | FILE_TXT | FILE_UNICODE);
   if(h == INVALID_HANDLE)
      return;
   FileWriteString(h, "<chart>\r\nscale=4\r\nmode=1\r\n<expert>\r\nname=" + MQLInfoString(MQL_PROGRAM_NAME) +
                   "\r\npath=Experts\\" + MQLInfoString(MQL_PROGRAM_NAME) +
                   ".ex5\r\nexpertmode=0\r\n<inputs>\r\nInpHelper=true\r\n</inputs>\r\n</expert>\r\n" +
                   "<window>\r\nheight=100.000000\r\nobjects=0\r\n<indicator>\r\nname=Main\r\npath=\r\napply=1\r\n" +
                   "show_data=1\r\n</indicator>\r\n</window>\r\n</chart>\r\n");
   FileClose(h);
   // The one that did not start would stay open, and another beside it every minute.
   if(g_helper_chart > 0)
      ChartClose(g_helper_chart);
   ResetLastError();
   long chart = ChartOpen(broker, PERIOD_H1);
   g_helper_chart = chart;
   if(chart <= 0)
      Print("DegenViewFileBridge: no chart for the helper (error ", GetLastError(), ")");
   if(chart > 0 && !ChartApplyTemplate(chart, "\\Files\\" + HELPER_TPL))
     {
      Print("DegenViewFileBridge: no helper (error ", GetLastError(), ")");
      ChartClose(chart);
     }
  }

// Whether the bars from `from` to `to` can be copied without waiting. False while the helper fetches
// them: ask again later with the same words. True after two minutes without a helper all the same, and
// after fifteen with one at work: a new terminal takes three or four for the years of one symbol.
bool IsFetched(const string broker, const ENUM_TIMEFRAMES tf, const datetime from, const datetime to)
  {
   string key = broker + "|" + IntegerToString((int)tf) + "|" + IntegerToString((long)from) + "|" + IntegerToString((long)to);
   if(key != g_asked_key)
     {
      OpenHelper(broker);
      g_asked_key = key;
      g_asked_id = (long)TimeLocal() * 10 + (g_asked_id + 1) % 10;
      g_asked_at = GetTickCount();
      WriteWhole(HELPER_FILE, IntegerToString(g_asked_id) + "|" + key + "\r\n");
      return false;
     }
   if(GlobalVariableCheck(HELPER_DONE) && (long)GlobalVariableGet(HELPER_DONE) == g_asked_id)
      return true;
   OpenHelper(broker);
   return GetTickCount() - g_asked_at > (uint)(IsAlive(HELPER_ALIVE) ? 900000 : 120000);
  }

// The helper's whole work: the request in the file, once.
void HelperStep()
  {
   static long done = 0;
   static uint said = 0;
   if(said == 0 || GetTickCount() - said > 1000)
     {
      said = (uint)MathMax(1, GetTickCount());
      GlobalVariableSet(HELPER_ALIVE, (double)TimeLocal());
      // Left alone, by a bridge that was taken off its chart: no use in staying.
      if(!IsAlive(BRIDGE_ALIVE))
        {
         GlobalVariableDel(HELPER_ALIVE);
         ChartClose(0);
         return;
        }
     }
   string lines[];
   string part[];
   if(ReadLines(HELPER_FILE, lines) != 1 || StringSplit(lines[0], '|', part) != 5)
      return;
   long id = StringToInteger(part[0]);
   if(id == done)
      return;
   MqlRates bars[];
   // Waits as long as it takes: a first answer may hold only what was here already.
   datetime from = (datetime)StringToInteger(part[3]);
   int before = -1;
   int same = 0;
   for(int i = 0; i < 40 && !IsStopped(); i++)
     {
      GlobalVariableSet(HELPER_ALIVE, (double)TimeLocal());
      int got = CopyRates(part[1], (ENUM_TIMEFRAMES)StringToInteger(part[2]), from,
                          (datetime)StringToInteger(part[4]), bars);
      // The broker may have nothing that old: then the answer that no longer grows is all there is.
      same = got > 0 && got == before ? same + 1 : 0;
      if(got > 0 && (same >= 4 || bars[0].time <= from + 5 * 86400))
         break;
      before = got > 0 ? got : -1;
      Sleep(500);
     }
   done = id;
   GlobalVariableSet(HELPER_DONE, (double)id);
  }

// Copies one stretch of history; false while MetaTrader is still downloading it (unless
// `accept` says to take what there is).
bool CopyStretch(const Series &series, const ENUM_TIMEFRAMES tf, const datetime from,
                 const datetime to, MqlRates &bars[], int &got, const bool accept)
  {
   ArraySetAsSeries(bars, false);
   got = 0;
   if(from >= to)
      return true;
   long server_first = 0;
   SeriesInfoInteger(series.broker, tf, SERIES_SERVER_FIRSTDATE, server_first);
   if(server_first > 0 && (datetime)server_first >= to)
      return true;   // the broker has nothing that old
   got = CopyRates(series.broker, tf, from, to, bars);
   if(got <= 0)
     {
      got = 0;
      return accept;
     }
   datetime wanted = from;
   if(server_first > 0 && (datetime)server_first > wanted)
      wanted = (datetime)server_first;
   // Weekends and holidays aside, the first bar should be close to what was asked for.
   if(bars[0].time > wanted + 5 * 86400 && !accept)
      return false;
   return true;
  }

// The older history goes out a few batches per timer event, so the live poll, which runs first on
// every event, is never held up by it (a whole symbol used to take ~40 s inside one event).
#define BF_BATCHES_PER_STEP 1


int      g_bf_series = -1;   // the series being backfilled, -1 for none
// The stretches in the order they are sent, each from its newest bar back: what is on the chart
// grows backwards from today, with no hole in it however soon it is interrupted. The minutes, whose
// days are there in hours already, come last.
#define BF_H1        0
#define BF_M15       1
#define BF_M1        2
const int BF_ORDER[3] = {BF_M15, BF_H1, BF_M1};
int      g_bf_at = 0;        // place in BF_ORDER of the next stretch to copy, 3 once all are sent
int      g_bf_stage = BF_H1; // the stretch in g_bf
datetime g_bf_m1_from = 0;
datetime g_bf_m15_from = 0;
MqlRates g_bf[];
int      g_bf_n = 0;
int      g_bf_i = 0;         // how many of g_bf are still to be sent, the oldest ones
datetime g_bf_to = 0;
datetime g_bf_resume = 0;   // the oldest bar sent before the terminal was closed, 0 for none
int      g_bf_counts[3];

//--- A new symbol's last year, in hours, before anybody's long history: that one takes minutes a
//--- symbol, in which a chart had sixteen hours of bars. The quarters and the minutes that come
//--- later replace the hours (HourStarts).
int      g_quick_series = -1;
MqlRates g_quick[];
int      g_quick_n = 0;
int      g_quick_i = 0;

void DropQuick()
  {
   g_quick_series = -1;
   ArrayFree(g_quick);
   g_quick_n = 0;
   g_quick_i = 0;
  }

bool NeedsQuick(const int i)
  {
   return g_series[i].synced && !g_series[i].backfilled && g_bf_series != i && g_series[i].quick_tries < 5 &&
          GlobalVariableCheck(FIRST_TAG + g_series[i].code) && !GlobalVariableCheck(QUICK_TAG + g_series[i].code);
  }

void QuickStep(const int idx)
  {
   // The hour of the first minute sent is whole in minutes only from there: hours stop before it.
   datetime to = (datetime)(((long)GlobalVariableGet(FIRST_TAG + g_series[idx].code) / 3600) * 3600);
   datetime from = (datetime)(((long)to / 86400 - QUICK_DAYS) * 86400);
   if(g_quick_series != idx)
     {
      DropQuick();
      if(!IsFetched(g_series[idx].broker, PERIOD_H1, from, to))
         return;
      ArraySetAsSeries(g_quick, false);
      int got = CopyRates(g_series[idx].broker, PERIOD_H1, from, to, g_quick);
      if(got <= 0)
        {
         g_series[idx].quick_tries++;
         g_asked_key = "";
         return;
        }
      g_quick_series = idx;
      g_quick_n = got;
     }
   int next = SendOlder(g_series[idx], g_quick, g_quick_n, g_quick_i, to, 1, true);
   if(next < 0)
      return;
   g_quick_i = next;
   if(g_quick_i < g_quick_n)
      return;
   PrintFormat("DegenViewFileBridge: %s last year: %d H1 bars", g_series[idx].broker, g_quick_n);
   GlobalVariableSet(QUICK_TAG + g_series[idx].code, 1.0);
   DropQuick();
  }

// A shorter bar replaces the hour sent before only if it has the hour's own time. Where nothing was
// traded in the hour's first minutes no bar has it, and the hour would stay: a flat one goes there.
void HourStarts(MqlRates &bars[], int &total)
  {
   int missing = 0;
   for(int i = 1; i < total; i++)
      if((long)bars[i].time % 3600 != 0 && (long)bars[i].time / 3600 != (long)bars[i - 1].time / 3600)
         missing++;
   if(missing == 0)
      return;
   MqlRates all[];
   ArrayResize(all, total + missing);
   int n = 0;
   for(int i = 0; i < total; i++)
     {
      if(i > 0 && (long)bars[i].time % 3600 != 0 && (long)bars[i].time / 3600 != (long)bars[i - 1].time / 3600)
        {
         all[n] = bars[i];
         all[n].time = (datetime)((long)bars[i].time / 3600 * 3600);
         all[n].high = bars[i].open;
         all[n].low = bars[i].open;
         all[n].close = bars[i].open;
         all[n].tick_volume = 0;
         all[n].real_volume = 0;
         n++;
        }
      all[n++] = bars[i];
     }
   ArraySwap(all, bars);
   total = n;
  }

// Where the backfill of a symbol had got to when the terminal was closed: without it a computer
// that is never on for long enough started from nothing every time.
#define BF_FROM_M1   "DVFB_BFDA1_"   // where its minutes start
#define BF_FROM_M15  "DVFB_BFDA15_"  // where its quarters start
#define BF_DONE_AT   "DVFB_BFPASSO_" // place in BF_ORDER * 1e10 + time of the oldest bar sent, or 0

void ForgetProgress(const string code)
  {
   GlobalVariableDel(BF_FROM_M1 + code);
   GlobalVariableDel(BF_FROM_M15 + code);
   GlobalVariableDel(BF_DONE_AT + code);
  }

void KeepProgress(const string code, const int at, const datetime oldest)
  {
   GlobalVariableSet(BF_FROM_M1 + code, (double)g_bf_m1_from);
   GlobalVariableSet(BF_FROM_M15 + code, (double)g_bf_m15_from);
   GlobalVariableSet(BF_DONE_AT + code, at * 10000000000.0 + (double)(long)oldest);
  }

// One step of the backfill of series `idx`: 1 finished, 0 more to do, -1 history not ready yet
// (or a file could not be written): a later event goes on from where this one stopped.
int BackfillStep(const int idx)
  {
   string code = g_series[idx].code;
   // Sent before and then left for a while: only the minutes in between are missing.
   bool is_gap = GlobalVariableCheck(GAP_TAG + code) && GlobalVariableCheck(BF_TAG + code);
   if(g_bf_series != idx)
     {
      datetime now = TimeTradeServer();
      g_bf_series = idx;
      g_bf_at = 0;
      g_bf_n = 0;
      g_bf_i = 0;
      g_bf_resume = 0;
      ArrayInitialize(g_bf_counts, 0);
      if(is_gap)
        {
         g_bf_at = 2;
         g_bf_m1_from = (datetime)GlobalVariableGet(GAP_TAG + code);
        }
      else if(GlobalVariableCheck(BF_DONE_AT + code) && GlobalVariableCheck(BF_FROM_M1 + code) &&
              GlobalVariableCheck(BF_FROM_M15 + code))
        {
         long kept = (long)GlobalVariableGet(BF_DONE_AT + code);
         g_bf_at = (int)(kept / 10000000000);
         g_bf_resume = (datetime)(kept % 10000000000);
         g_bf_m1_from = (datetime)GlobalVariableGet(BF_FROM_M1 + code);
         g_bf_m15_from = (datetime)GlobalVariableGet(BF_FROM_M15 + code);
         PrintFormat("DegenViewFileBridge: %s older history goes on from %s", g_series[idx].broker,
                     TimeToString(g_bf_resume));
        }
      else
        {
         g_bf_m1_from = (datetime)(((long)(now - BF_M1_DAYS * 86400) / 86400) * 86400);
         // Quarters from the broker's first one (whole days), hours only before it.
         long m15_first = 0;
         SeriesInfoInteger(g_series[idx].broker, PERIOD_M15, SERIES_SERVER_FIRSTDATE, m15_first);
         g_bf_m15_from = BF_H1_FROM;
         if(m15_first > 0 && (datetime)m15_first > BF_H1_FROM)
            g_bf_m15_from = (datetime)((m15_first / 86400 + 1) * 86400);
         if(g_bf_m15_from > g_bf_m1_from)
            g_bf_m15_from = g_bf_m1_from;
        }
     }
   if(g_bf_i <= 0)
     {
      if(g_bf_at >= 3)
        {
         PrintFormat("DegenViewFileBridge: %s older history: %d H1, %d M15, %d M1 bars",
                     g_series[idx].broker, g_bf_counts[BF_H1], g_bf_counts[BF_M15], g_bf_counts[BF_M1]);
         GlobalVariableSet(BF_TAG + code, 1.0);
         GlobalVariableDel(GAP_TAG + code);
         ForgetProgress(code);
         g_bf_series = -1;
         ArrayFree(g_bf);
         g_bf_n = 0;
         g_bf_i = 0;
         return 1;
        }
      bool accept = g_series[idx].bf_tries >= 20;
      datetime now = TimeTradeServer();
      bool ok;
      int stage = BF_ORDER[g_bf_at];
      // The day, not the moment: the same words until the helper has answered.
      datetime end = (datetime)(((long)now / 86400 + 2) * 86400);
      if(stage == BF_H1 && g_bf_m15_from > BF_H1_FROM && !IsFetched(g_series[idx].broker, PERIOD_H1, BF_H1_FROM, g_bf_m15_from))
         return 0;
      if(stage == BF_M15 && !IsFetched(g_series[idx].broker, PERIOD_M15, g_bf_m15_from, g_bf_m1_from))
         return 0;
      if(stage == BF_M1 && !IsFetched(g_series[idx].broker, PERIOD_M1, g_bf_m1_from, end))
         return 0;
      if(stage == BF_H1)
        {
         ok = CopyStretch(g_series[idx], PERIOD_H1, BF_H1_FROM, g_bf_m15_from, g_bf, g_bf_n, accept);
         g_bf_to = g_bf_m15_from;
        }
      else if(stage == BF_M15)
        {
         ok = CopyStretch(g_series[idx], PERIOD_M15, g_bf_m15_from, g_bf_m1_from, g_bf, g_bf_n, accept);
         g_bf_to = g_bf_m1_from;
        }
      else
        {
         ok = CopyStretch(g_series[idx], PERIOD_M1, g_bf_m1_from, now + 86400, g_bf, g_bf_n, accept);
         // The minute bars stop at the live position, which the poll keeps sending.
         g_bf_to = g_series[idx].have_sent ? g_series[idx].last_sent.time : now;
        }
      if(!ok)
        {
         g_bf_n = 0;
         g_bf_i = 0;
         return -1;
        }
      if(stage != BF_H1 && g_bf_n > 0 && GlobalVariableCheck(FIRST_TAG + code))
         HourStarts(g_bf, g_bf_n);
      // The minutes are always sent whole: those of the days it was closed are among them.
      if(g_bf_resume > 0 && stage != BF_M1 && g_bf_resume < g_bf_to)
         g_bf_to = g_bf_resume;
      g_bf_resume = 0;
      g_bf_i = g_bf_n;
      while(g_bf_i > 0 && g_bf[g_bf_i - 1].time >= g_bf_to)
         g_bf_i--;
      g_bf_counts[stage] = g_bf_i;
      g_bf_stage = stage;
      g_bf_at++;
      if(g_bf_i == 0)
        {
         if(!is_gap)
            KeepProgress(code, g_bf_at, 0);
         return 0;
        }
     }
   int start = MathMax(0, g_bf_i - OLDER_BARS);
   if(SendOlder(g_series[idx], g_bf, g_bf_i, start, g_bf_to, BF_BATCHES_PER_STEP, g_bf_stage != BF_M1) < 0)
      return -1;
   g_bf_i = start;
   if(!is_gap)
      KeepProgress(code, start > 0 ? g_bf_at - 1 : g_bf_at, start > 0 ? g_bf[start].time : 0);
   return 0;
  }

//--- economic calendar (18/12/2026): every minute the MetaQuotes calendar of this terminal is
//--- written whole to MQL5\Files\degenview_calendar.json, which DegenView reads to draw the news.
string CalendarNumber(const double value, const int digits, const int unit, const int multiplier)
  {
   string text = DoubleToString(value, MathMax(0, MathMin(digits, 4)));
   if(multiplier == CALENDAR_MULTIPLIER_THOUSANDS)      text += "K";
   else if(multiplier == CALENDAR_MULTIPLIER_MILLIONS)  text += "M";
   else if(multiplier == CALENDAR_MULTIPLIER_BILLIONS)  text += "B";
   else if(multiplier == CALENDAR_MULTIPLIER_TRILLIONS) text += "T";
   if(unit == CALENDAR_UNIT_PERCENT)
      text += "%";
   return JsonText(text);
  }

// The calendar from `from` to `to` (server time) as DegenView reads it: moderate and high
// importance only. `false` when the terminal has no calendar for it.
// `out` gets the items, comma separated, after what it holds (`first`: nothing yet).
bool CalendarItems(const datetime from, const datetime to, string &out, bool &first)
  {
   MqlCalendarValue values[];
   ResetLastError();
   int total = CalendarValueHistory(values, from, to);
   if(total <= 0)
     {
      Print("DegenViewFileBridge: no calendar from ", TimeToString(from), " to ", TimeToString(to), " (error ", GetLastError(), ")");
      return false;
     }
   ulong cached_event = 0;
   MqlCalendarEvent event;
   MqlCalendarCountry country;
   long cached_country = -1;
   for(int i = 0; i < total; i++)
     {
      if(values[i].event_id != cached_event)
        {
         if(!CalendarEventById(values[i].event_id, event))
            continue;
         cached_event = values[i].event_id;
        }
      if(event.importance != CALENDAR_IMPORTANCE_MODERATE && event.importance != CALENDAR_IMPORTANCE_HIGH)
         continue;
      if(event.country_id != cached_country)
        {
         if(!CalendarCountryById(event.country_id, country))
            continue;
         cached_country = event.country_id;
        }
      string item = "{\"id\":" + IntegerToString((long)values[i].id) +
                    ",\"t\":" + IntegerToString((long)ToUtcUncached(values[i].time) * 1000) +
                    ",\"cur\":" + JsonText(country.currency) +
                    ",\"cc\":" + JsonText(country.code) +
                    ",\"name\":" + JsonText(event.name) +
                    ",\"imp\":" + IntegerToString(event.importance == CALENDAR_IMPORTANCE_HIGH ? 3 : 2) +
                    ",\"mode\":" + IntegerToString((int)event.time_mode) +
                    ",\"impact\":" + IntegerToString((int)values[i].impact_type) +
                    ",\"a\":" + (values[i].HasActualValue() ? CalendarNumber(values[i].GetActualValue(), (int)event.digits, (int)event.unit, (int)event.multiplier) : "null") +
                    ",\"f\":" + (values[i].HasForecastValue() ? CalendarNumber(values[i].GetForecastValue(), (int)event.digits, (int)event.unit, (int)event.multiplier) : "null") +
                    ",\"p\":" + (values[i].HasPreviousValue() ? CalendarNumber(values[i].GetPreviousValue(), (int)event.digits, (int)event.unit, (int)event.multiplier) : "null") +
                    "}";
      if(!first)
         StringAdd(out, ",");
      StringAdd(out, item);
      first = false;
     }
   return true;
  }

string CalendarHead()
  {
   return "{\"generated\":" + IntegerToString((long)TimeGMT() * 1000) + ",\"events\":[";
  }

// Writes `text` to MQL5\Files\`name` through a temporary file, so DegenView never reads half.
void WriteWhole(const string name, const string text)
  {
   string temporary = name + ".tmp";
   int h = FileOpen(temporary, FILE_WRITE | FILE_TXT | FILE_ANSI, 0, CP_UTF8);
   if(h == INVALID_HANDLE)
     {
      Print("DegenViewFileBridge: cannot write ", name, " (error ", GetLastError(), ")");
      return;
     }
   FileWriteString(h, text);
   FileClose(h);
   if(!FileMove(temporary, 0, name, FILE_REWRITE))
      Print("DegenViewFileBridge: cannot rename ", name, " (error ", GetLastError(), ")");
  }

void ExportCalendar()
  {
   datetime now = TimeTradeServer();
   string out = CalendarHead();
   bool first = true;
   if(CalendarItems(now - 45 * 86400, now + 21 * 86400, out, first))
      WriteWhole("degenview_calendar.json", out + "]}");
  }

//--- 18/12/2026: the years before, for DegenView's replays and backtests of old dates, in
//--- degenview_calendar_history.json. It overlaps the live file by a few days, and DegenView keeps
//--- each release once. Written when missing or a week old, one quarter per timer pass (all of it
//--- at once holds up the prices for minutes), a quarter at a time anyway: the calendar answers
//--- no data for a span of years.
const string HISTORY_FILE = "degenview_calendar_history.json";
datetime g_history_from = 0;   // the next quarter to read; 0 while no export runs
datetime g_history_end = 0;
string   g_history_parts[];
bool     g_history_first = true;

bool HistoryIsDue()
  {
   if(!FileIsExist(HISTORY_FILE))
      return true;
   int h = FileOpen(HISTORY_FILE, FILE_READ | FILE_BIN);
   if(h == INVALID_HANDLE)
      return true;
   datetime modified = (datetime)FileGetInteger(h, FILE_MODIFY_DATE);
   FileClose(h);
   return TimeLocal() - modified > 7 * 86400;
  }

void StartCalendarHistory()
  {
   if(g_history_from != 0 || !HistoryIsDue())
      return;
   g_history_end = TimeTradeServer() - 40 * 86400;
   g_history_from = D'2015.01.01';
   g_history_first = true;
   ArrayResize(g_history_parts, 0);
  }

void StepCalendarHistory()
  {
   if(g_history_from == 0)
      return;
   if(g_history_from < g_history_end)
     {
      datetime to = g_history_from + 91 * 86400;
      if(to > g_history_end)
         to = g_history_end;
      string part = "";
      if(CalendarItems(g_history_from, to, part, g_history_first) && StringLen(part) > 0)
        {
         int n = ArraySize(g_history_parts);
         ArrayResize(g_history_parts, n + 1);
         g_history_parts[n] = part;
        }
      g_history_from = to;
      return;
     }
   int n = ArraySize(g_history_parts);
   if(n > 0)
     {
      string out = CalendarHead();
      for(int i = 0; i < n; i++)
         StringAdd(out, g_history_parts[i]);
      WriteWhole(HISTORY_FILE, out + "]}");
     }
   Print("DegenViewFileBridge: calendar history written, ", n, " quarters");
   ArrayResize(g_history_parts, 0);
   g_history_from = 0;
  }

//+------------------------------------------------------------------+
//| What the app asks for. It writes small text files into            |
//| MQL5\Files\ombra_comandi (whole, then renamed to .txt), one       |
//| command each, fields separated by |:                              |
//|   ADD|<broker symbol>                                             |
//|   HISTORY|<code>|<from, UTC seconds>|<to, UTC seconds>            |
//| The answers are two files, written whole: ombra_simboli.json, the |
//| broker's symbols, and ombra_storico.json, how far back 5-minute   |
//| bars go and how the downloads are doing. Nothing here trades.     |
//+------------------------------------------------------------------+
#define COMMANDS     "ombra_comandi"
#define EXTRA_FILE   "ombra_extra.txt"
#define SYMBOLS_FILE "ombra_simboli.json"
#define STATUS_FILE  "ombra_storico.json"
#define JOB_TRIES    90
#define JOB_CHUNK    (31 * 86400)

struct Job
  {
   string   code;
   datetime from;     // server time
   datetime to;
   datetime next;     // where the next stretch starts
   int      tries;
   int      sent;
   string   state;    // waiting, working, done, none, failed
   datetime asked_from; // as the app wrote them, UTC
   datetime asked_to;
  };

Job    g_jobs[];
uint   g_symbols_at = 0;
bool   g_status_changed = true;

// Symbols the terminal did not know when it was asked: its list comes in after it connects.
string g_later[];
string g_refused[];

void AddOrLater(const string n)
  {
   if(AddSeries(n) || n == "" || SeriesOf(CodeFor(n)) >= 0)
      return;
   int k = ArraySize(g_later);
   ArrayResize(g_later, k + 1);
   g_later[k] = n;
  }

void TryLater()
  {
   static uint tried = 0;
   if(ArraySize(g_later) == 0 || GetTickCount() - tried < 5000 || !TerminalInfoInteger(TERMINAL_CONNECTED))
      return;
   tried = GetTickCount();
   for(int i = ArraySize(g_later) - 1; i >= 0; i--)
      if(AddSeries(g_later[i]) || SeriesOf(CodeFor(g_later[i])) >= 0)
        {
         ArrayRemove(g_later, i, 1);
         g_symbols_at = 0;
         g_status_changed = true;
        }
  }

// Whether a series may be asked for its history now. After 60 tries it no longer holds up the
// others, but is asked again twice a minute.
bool MayTry(const int i)
  {
   if(g_series[i].synced || !TerminalInfoInteger(TERMINAL_CONNECTED))
      return false;
   return g_series[i].tries == 0 ||
          GetTickCount() - g_series[i].tried_at > (uint)(g_series[i].tries < 60 ? 500 : 30000);
  }

bool AddSeries(string n)
  {
   StringTrimLeft(n);
   StringTrimRight(n);
   if(n == "" || !SymbolSelect(n, true))
      return false;
   string code = CodeFor(n);
   if(code == "" || SeriesOf(code) >= 0)
      return false;
   int k = ArraySize(g_series);
   ArrayResize(g_series, k + 1);
   g_series[k].broker = n;
   g_series[k].code = code;
   g_series[k].synced = false;
   g_series[k].have_sent = false;
   g_series[k].tries = 0;
   g_series[k].tried_at = 0;
   g_series[k].m5_first = 0;
   g_series[k].bf_tries = 0;
   g_series[k].quick_tries = 0;
   // Got, not only looked for: MetaTrader forgets a variable nobody has read for four weeks.
   g_series[k].backfilled = GlobalVariableCheck(BF_TAG + code) && GlobalVariableGet(BF_TAG + code) > 0 &&
                            !GlobalVariableCheck(GAP_TAG + code);
   g_series[k].digits = (int)SymbolInfoInteger(n, SYMBOL_DIGITS);
   g_series[k].last_tick = 0;
   return true;
  }

int SeriesOf(const string code)
  {
   for(int i = 0; i < ArraySize(g_series); i++)
      if(g_series[i].code == code)
         return i;
   return -1;
  }

// The lines of a small text file that are not empty.
int ReadLines(const string name, string &lines[])
  {
   ArrayResize(lines, 0);
   int h = FileOpen(name, FILE_READ | FILE_TXT | FILE_ANSI | FILE_SHARE_READ, 0, CP_UTF8);
   if(h == INVALID_HANDLE)
      return 0;
   while(!FileIsEnding(h) && ArraySize(lines) < 1000)
     {
      string line = FileReadString(h);
      StringTrimLeft(line);
      StringTrimRight(line);
      if(line == "")
         continue;
      int k = ArraySize(lines);
      ArrayResize(lines, k + 1);
      lines[k] = line;
     }
   FileClose(h);
   return ArraySize(lines);
  }

void Remember(const string broker)
  {
   string lines[];
   int n = ReadLines(EXTRA_FILE, lines);
   string out = "";
   for(int i = 0; i < n; i++)
     {
      if(lines[i] == broker)
         return;
      out += lines[i] + "\r\n";
     }
   WriteWhole(EXTRA_FILE, out + broker + "\r\n");
  }

datetime FromUtc(const datetime utc) { return (datetime)((long)utc + OffsetAtUtc(utc)); }

bool IsRunning(const Job &job) { return job.state == "waiting" || job.state == "working"; }
bool NeedsBackfill(const int i) { return !g_series[i].backfilled && g_series[i].bf_tries < 40; }

// Only the days the terminal was closed are missing: soon sent, and a hole near today until then.
bool IsGap(const int i)
  {
   return g_series[i].synced && NeedsBackfill(i) && GlobalVariableCheck(GAP_TAG + g_series[i].code) &&
          GlobalVariableCheck(BF_TAG + g_series[i].code);
  }

// A new symbol's last year, and such days, go before every download: with many symbols added at once, their charts
// would stay all but empty until years of the others had come.
bool IsQuickWaiting()
  {
   // It waits itself for symbols that are still loading: the downloads go on meanwhile.
   for(int i = 0; i < ArraySize(g_series); i++)
      if(!g_series[i].synced && g_series[i].tries < 60)
         return false;
   for(int i = 0; i < ArraySize(g_series); i++)
      if(g_quick_series == i || NeedsQuick(i) || IsGap(i))
         return true;
   return false;
  }

// A download that can go on now: older history waits for it, since the helper does one thing at a time.
bool IsJobReady()
  {
   if(IsQuickWaiting())
      return false;
   for(int i = 0; i < ArraySize(g_jobs); i++)
     {
      int idx = IsRunning(g_jobs[i]) ? SeriesOf(g_jobs[i].code) : -1;
      if(idx >= 0 && g_series[idx].synced && !NeedsBackfill(idx))
         return true;
     }
   return false;
  }

void Refuse(const string code)
  {
   for(int i = 0; i < ArraySize(g_refused); i++)
      if(g_refused[i] == code)
         return;
   int k = ArraySize(g_refused);
   ArrayResize(g_refused, k + 1);
   g_refused[k] = code;
  }

void TakeCommand(const string line)
  {
   string part[];
   int n = StringSplit(line, '|', part);
   if(n == 2 && part[0] == "ADD")
     {
      if(AddSeries(part[1]))
        {
         Remember(part[1]);
         Print("DegenViewFileBridge: added ", part[1]);
        }
      else
        {
         // Known already but given up on: try again.
         int known = SeriesOf(CodeFor(part[1]));
         if(known >= 0 && g_series[known].broker == part[1])
           {
            if(!g_series[known].synced)
               g_series[known].tries = 0;
           }
         else
           {
            Refuse(CodeFor(part[1]));
            Print("DegenViewFileBridge: cannot add ", part[1], " (error ", GetLastError(), ")");
           }
        }
      g_symbols_at = 0;
      g_status_changed = true;
      return;
     }
   if(n == 4 && part[0] == "HISTORY")
     {
      datetime from = (datetime)StringToInteger(part[2]);
      datetime to = (datetime)StringToInteger(part[3]);
      if(from <= 0 || to <= from || SeriesOf(part[1]) < 0)
         return;
      // Asked again: the old answer goes.
      for(int i = ArraySize(g_jobs) - 1; i >= 0; i--)
         if(g_jobs[i].code == part[1] && g_jobs[i].asked_from == from && g_jobs[i].asked_to == to)
           {
            if(IsRunning(g_jobs[i]))
               return;
            ArrayRemove(g_jobs, i, 1);
           }
      if(ArraySize(g_jobs) >= 200)
         ArrayRemove(g_jobs, 0, 1);
      int k = ArraySize(g_jobs);
      ArrayResize(g_jobs, k + 1);
      g_jobs[k].code = part[1];
      g_jobs[k].asked_from = from;
      g_jobs[k].asked_to = to;
      g_jobs[k].from = FromUtc(from);
      g_jobs[k].to = FromUtc(to);
      g_jobs[k].next = g_jobs[k].from;
      g_jobs[k].tries = 0;
      g_jobs[k].sent = 0;
      g_jobs[k].state = "waiting";
      g_status_changed = true;
     }
  }

void ReadCommands()
  {
   static uint looked = 0;
   if(GetTickCount() - looked < 500)
      return;
   looked = GetTickCount();
   string name;
   long search = FileFindFirst(COMMANDS + "\\*.txt", name);
   if(search == INVALID_HANDLE)
      return;
   string names[];
   do
     {
      int k = ArraySize(names);
      ArrayResize(names, k + 1);
      names[k] = name;
     }
   while(FileFindNext(search, name) && ArraySize(names) < 200);
   FileFindClose(search);
   for(int i = 0; i < ArraySize(names); i++)
     {
      string file = COMMANDS + "\\" + names[i];
      string lines[];
      int n = ReadLines(file, lines);
      if(!FileDelete(file))
         continue;   // still held by the app or an antivirus: next time
      for(int l = 0; l < n; l++)
         TakeCommand(lines[l]);
     }
  }

// Five-minute bars of one job, a month at a time. MetaTrader downloads what it does not have in
// the background, so a stretch is asked for again until it is in.
MqlRates g_job_bars[];      // the stretch being sent, a piece at a time: no price waits for a month
int      g_job_total = 0;
int      g_job_at = 0;
datetime g_job_to = 0;
string   g_job_code = "";

void StepJobs()
  {
   if(IsQuickWaiting())
      return;
   static uint stepped = 0;
   static uint wait = 0;
   if(GetTickCount() - stepped < wait)
      return;
   stepped = GetTickCount();
   wait = 200;
   // Tries made while there is no connection would say the broker has nothing.
   if(!TerminalInfoInteger(TERMINAL_CONNECTED))
     {
      wait = 1000;
      return;
     }
   int at = -1;
   int idx = -1;
   // The one begun, then the first that can: its series known to the app, and its older history
   // sent, whose longer bars would replace these.
   for(int pass = 0; pass < 2 && at < 0; pass++)
      for(int i = 0; i < ArraySize(g_jobs) && at < 0; i++)
        {
         if(g_jobs[i].state != (pass == 0 ? "working" : "waiting"))
            continue;
         idx = SeriesOf(g_jobs[i].code);
         if(idx < 0)
           {
            g_jobs[i].state = "failed";
            g_status_changed = true;
           }
         else if(g_series[idx].synced && !NeedsBackfill(idx))
            at = i;
        }
   if(at < 0)
      return;
   if(g_job_total > 0)
     {
      if(g_job_code != g_jobs[at].code || g_jobs[at].state != "working")
         g_job_total = 0;   // the job it was for is gone
      else
        {
         int next = SendOlder(g_series[idx], g_job_bars, g_job_total, g_job_at, g_job_to, 1);
         if(next < 0)
           {
            wait = 2000;
            return;
           }
         g_job_at = next;
         if(next < g_job_total)
           {
            wait = 0;
            return;
           }
         g_jobs[at].sent += g_job_total;
         KeepFine(g_jobs[at].code, g_jobs[at].next, g_job_to);
         SaveFine();
         g_jobs[at].tries = 0;
         g_jobs[at].next = g_job_to;
         g_job_total = 0;
         ArrayFree(g_job_bars);
         g_status_changed = true;
         return;
        }
     }
   if(g_jobs[at].state == "waiting")
     {
      g_jobs[at].state = "working";
      g_status_changed = true;
     }
   long first = g_series[idx].m5_first;
   if(first > 0 && (datetime)first > g_jobs[at].next)
      g_jobs[at].next = (datetime)MathMin((long)first, (long)g_jobs[at].to);
   if(g_jobs[at].next >= g_jobs[at].to)
     {
      g_jobs[at].state = g_jobs[at].sent > 0 ? "done" : "none";
      g_status_changed = true;
      return;
     }
   datetime to = (datetime)MathMin((long)g_jobs[at].next + JOB_CHUNK, (long)g_jobs[at].to);
   // No crumbs at the end: an hour left over by a clock change has no bars of its own to wait for.
   if((long)g_jobs[at].to - (long)to < 5 * 86400)
      to = g_jobs[at].to;
   if(!IsFetched(g_series[idx].broker, PERIOD_M5, g_jobs[at].next, to - 1))
      return;
   int got = 0;
   bool accept = g_jobs[at].tries >= ((long)to - (long)g_jobs[at].next < 5 * 86400 ? 10 : JOB_TRIES);
   if(!CopyStretch(g_series[idx], PERIOD_M5, g_jobs[at].next, to - 1, g_job_bars, got, accept))
     {
      g_jobs[at].tries++;
      wait = 1000;
      return;
     }
   if(got > 0)
     {
      g_job_total = got;
      g_job_at = 0;
      g_job_to = to;
      g_job_code = g_jobs[at].code;
      return;
     }
   // Nothing after all those tries: the broker has none, and the rest need not wait as long.
   g_jobs[at].tries = accept ? JOB_TRIES - 5 : 0;
   g_jobs[at].next = to;
   g_status_changed = true;
  }

void ExportStatus()
  {
   static uint written = 0;
   uint since = GetTickCount() - written;
   if(written != 0 && since < (g_status_changed ? 500 : 10000))
      return;
   written = GetTickCount();
   g_status_changed = false;
   string out = "{\"version\":2,\"at\":" + IntegerToString((long)TimeGMT() * 1000) +
                ",\"connected\":" + (TerminalInfoInteger(TERMINAL_CONNECTED) ? "true" : "false") +
                ",\"max_bars\":" + IntegerToString(TerminalInfoInteger(TERMINAL_MAXBARS)) +
                ",\"series\":[";
   for(int i = 0; i < ArraySize(g_series); i++)
     {
      // Asked only of a symbol whose bars are in: of another, this waits for them.
      if(g_series[i].synced && g_series[i].m5_first == 0)
         SeriesInfoInteger(g_series[i].broker, PERIOD_M5, SERIES_SERVER_FIRSTDATE, g_series[i].m5_first);
      long first = g_series[i].m5_first;
      if(i > 0)
         StringAdd(out, ",");
      StringAdd(out, "{\"code\":\"" + g_series[i].code + "\",\"broker\":" + JsonText(g_series[i].broker) +
                ",\"synced\":" + (g_series[i].synced ? "true" : "false") +
                ",\"m5_from\":" + (first > 0 ? IntegerToString((long)ToUtc((datetime)first) * 1000) : "null") + "}");
     }
   StringAdd(out, "],\"refused\":[");
   for(int i = 0; i < ArraySize(g_refused); i++)
      StringAdd(out, (i > 0 ? "," : "") + "\"" + g_refused[i] + "\"");
   StringAdd(out, "],\"jobs\":[");
   for(int i = 0; i < ArraySize(g_jobs); i++)
     {
      double span = (double)((long)g_jobs[i].to - (long)g_jobs[i].from);
      int percent = (int)(100.0 * (double)((long)g_jobs[i].next - (long)g_jobs[i].from) / MathMax(1.0, span));
      if(i > 0)
         StringAdd(out, ",");
      StringAdd(out, "{\"code\":\"" + g_jobs[i].code + "\",\"from\":" + IntegerToString((long)g_jobs[i].asked_from * 1000) +
                ",\"to\":" + IntegerToString((long)g_jobs[i].asked_to * 1000) +
                ",\"state\":\"" + g_jobs[i].state + "\",\"percent\":" + IntegerToString(percent) +
                ",\"bars\":" + IntegerToString(g_jobs[i].sent) + "}");
     }
   WriteWhole(STATUS_FILE, out + "]}");
  }

// Every symbol the broker offers, for the app's search: at start, after an ADD and every hour.
void ExportSymbols()
  {
   if(g_symbols_at != 0 && GetTickCount() - g_symbols_at < 3600000)
      return;
   int all = SymbolsTotal(false);
   if(all <= 0)
      return;
   g_symbols_at = MathMax(1, GetTickCount());
   string out;
   StringReserve(out, all * 200);
   out = "{\"symbols\":[";
   bool first = true;
   for(int i = 0; i < all; i++)
     {
      string n = SymbolName(i, false);
      string code = CodeFor(n);
      if(code == "" || StringFind(n, "|") >= 0)
         continue;
      if(!first)
         StringAdd(out, ",");
      first = false;
      StringAdd(out, "{\"broker\":" + JsonText(n) + ",\"code\":\"" + code + "\",\"name\":" +
                JsonText(SymbolInfoString(n, SYMBOL_DESCRIPTION)) + ",\"path\":" +
                JsonText(SymbolInfoString(n, SYMBOL_PATH)) + ",\"sent\":" +
                (SeriesOf(code) >= 0 ? "true" : "false") + "}");
     }
   WriteWhole(SYMBOLS_FILE, out + "]}");
  }

int OnInit()
  {
   if(InpHelper)
     {
      ChartSetString(0, CHART_COMMENT, HELPER_NAME);
      EventSetMillisecondTimer(100);
      return INIT_SUCCEEDED;
     }
   string names[];
   int count = 0;
   string list = InpWatchlist;
   StringTrimLeft(list);
   StringTrimRight(list);
   if(list != "")
      count = StringSplit(list, ',', names);
   else
     {
      count = SymbolsTotal(true);
      ArrayResize(names, count);
      for(int i = 0; i < count; i++)
         names[i] = SymbolName(i, true);
     }
   // Add every symbol whose folder starts with one of InpAlsoFolders.
   string prefixes[];
   int np = StringSplit(InpAlsoFolders, ';', prefixes);
   string excluded = "," + InpExclude + ",";
   if(np > 0)
     {
      int all = SymbolsTotal(false);
      for(int i = 0; i < all; i++)
        {
         string n = SymbolName(i, false);
         if(StringFind(excluded, "," + n + ",") >= 0)
            continue;
         string path = SymbolInfoString(n, SYMBOL_PATH);
         for(int p = 0; p < np; p++)
            if(prefixes[p] != "" && StringFind(path, prefixes[p]) == 0)
              {
               ArrayResize(names, count + 1);
               names[count++] = n;
               break;
              }
        }
     }
   ArrayResize(g_series, 0);
   LoadFine();
   ArrayResize(g_later, 0);
   for(int i = 0; i < count; i++)
      AddOrLater(names[i]);
   // The ones added from the app.
   string extra[];
   int extras = ReadLines(EXTRA_FILE, extra);
   for(int i = 0; i < extras; i++)
      AddOrLater(extra[i]);
   FolderCreate(COMMANDS);
   g_symbols_at = 0;
   FolderCreate(InpFolder);
   EventSetMillisecondTimer(MathMax(50, InpLiveMs));
   Comment("DegenViewFileBridge\n", ArraySize(g_series), " symbols, starting");
   return INIT_SUCCEEDED;
  }

void OnDeinit(const int reason)
  {
   EventKillTimer();
   if(InpHelper)
     {
      GlobalVariableDel(HELPER_ALIVE);
      if(reason == REASON_CLOSE)
         ChartClose(0);
      return;
     }
   CloseFetching();
   GlobalVariableDel(BRIDGE_ALIVE);
   // The terminal opens a chart for the bridge at every start: kept, they would pile up.
   if(reason == REASON_CLOSE)
      ChartClose(0);
   Comment("");
  }

// The app leaves this file when it does not know a symbol any more, with its code in a line, or *
// for all of them (new or emptied data): what was sent is forgotten and sent again.
#define RESYNC_FILE "degenview_resync"

void ResyncIfAsked()
  {
   static uint looked = 0;
   if(GetTickCount() - looked < 2000)
      return;
   looked = GetTickCount();
   if(!FileIsExist(RESYNC_FILE))
      return;
   string codes[];
   int n = ReadLines(RESYNC_FILE, codes);
   if(n == 0 || !FileDelete(RESYNC_FILE))
      return;
   for(int c = 0; c < n; c++)
      for(int i = 0; i < ArraySize(g_series); i++)
         if(codes[c] == "*" || codes[c] == g_series[i].code)
            Forget(i);
   SaveFine();
   g_status_changed = true;
  }

void Forget(const int i)
  {
   string code = g_series[i].code;
   GlobalVariableDel("DVFB_" + code);
   GlobalVariableDel(BF_TAG + code);
   GlobalVariableDel(GAP_TAG + code);
   GlobalVariableDel(FIRST_TAG + code);
   GlobalVariableDel(QUICK_TAG + code);
   ForgetProgress(code);
   if(g_quick_series == i)
      DropQuick();
   g_series[i].quick_tries = 0;
   g_series[i].synced = false;
   g_series[i].have_sent = false;
   g_series[i].tries = 0;
   g_series[i].bf_tries = 0;
   g_series[i].backfilled = false;
   g_series[i].last_tick = 0;
   for(int k = ArraySize(g_fine) - 1; k >= 0; k--)
      if(g_fine[k].code == code)
         ArrayRemove(g_fine, k, 1);
   for(int k = ArraySize(g_jobs) - 1; k >= 0; k--)
      if(g_jobs[k].code == code)
        {
         if(!IsRunning(g_jobs[k]))
           {
            ArrayRemove(g_jobs, k, 1);
            continue;
           }
         g_jobs[k].state = "waiting";
         g_jobs[k].next = g_jobs[k].from;
         g_jobs[k].tries = 0;
         g_jobs[k].sent = 0;
        }
   if(g_bf_series == i)
     {
      g_bf_series = -1;
      ArrayFree(g_bf);
      g_bf_n = 0;
      g_bf_i = 0;
     }
   Print("DegenViewFileBridge: asked to send ", code, " again");
  }

// Two copies would send every price twice: only the one on the chart with the lowest number works.
bool AnotherRuns()
  {
   static uint looked = 0;
   static bool another = false;
   if(looked != 0 && GetTickCount() - looked < 1000)
      return another;
   looked = (uint)MathMax(1, GetTickCount());
   another = false;
   string me = MQLInfoString(MQL_PROGRAM_NAME);
   for(long id = ChartFirst(); id >= 0 && !another; id = ChartNext(id))
      if(id < ChartID() && ChartGetString(id, CHART_EXPERT_NAME) == me &&
         ChartGetString(id, CHART_COMMENT) != HELPER_NAME)
         another = true;
   return another;
  }

void OnTimer()
  {
   if(InpHelper)
     {
      HelperStep();
      return;
     }
   if(AnotherRuns())
     {
      Comment("DegenViewFileBridge\nalready running on another chart");
      return;
     }
   static uint alive = 0;
   if(alive == 0 || GetTickCount() - alive > 1000)
     {
      alive = (uint)MathMax(1, GetTickCount());
      GlobalVariableSet(BRIDGE_ALIVE, (double)TimeLocal());
     }
   ResyncIfAsked();
   TryLater();
   ReadCommands();
   // Live first: every event sends the new ticks of every symbol before any history work.
   int synced = 0;
   for(int i = 0; i < ArraySize(g_series); i++)
     {
      if(!g_series[i].synced)
         continue;
      Poll(g_series[i]);
      synced++;
     }
   // One unsynced series per timer event: history is heavy.
   for(int i = 0; i < ArraySize(g_series); i++)
      if(MayTry(i))
        {
         // A symbol whose history does not load is retried 60 times, then left out
         // so it does not hold up the others.
         if(!Sync(g_series[i]))
           {
            g_series[i].tries++;
            g_series[i].tried_at = GetTickCount();
            continue;
           }
         else
            g_status_changed = true;
         break;
        }
   // Then, one symbol at a time and a few batches per event, the older history (once per symbol).
   bool all_synced = true;
   for(int i = 0; i < ArraySize(g_series); i++)
      if(!g_series[i].synced && g_series[i].tries < 60)
         all_synced = false;
   if(all_synced && TerminalInfoInteger(TERMINAL_CONNECTED) && !IsJobReady())
     {
      int quick = g_quick_series;
      for(int i = 0; i < ArraySize(g_series) && quick < 0; i++)
         if(NeedsQuick(i))
            quick = i;
      int pick = quick >= 0 ? -1 : g_bf_series;
      if(quick < 0 && (pick < 0 || !IsGap(pick)))
         for(int i = 0; i < ArraySize(g_series); i++)
            if(IsGap(i))
              {
               pick = i;
               break;
              }
      // A download waits for its series' older history: that one goes first.
      for(int j = 0; j < ArraySize(g_jobs) && pick < 0 && quick < 0; j++)
         if(IsRunning(g_jobs[j]))
           {
            int wanted = SeriesOf(g_jobs[j].code);
            if(wanted >= 0 && g_series[wanted].synced && NeedsBackfill(wanted))
               pick = wanted;
           }
      for(int pass = 0; pass < 2 && pick < 0 && quick < 0; pass++)
         for(int i = 0; i < ArraySize(g_series); i++)
            if(g_series[i].synced && NeedsBackfill(i) &&
               (pass == 1 || StringFind("," + InpFirst + ",", "," + g_series[i].broker + ",") >= 0))
              {
               pick = i;
               break;
              }
      if(quick >= 0)
         QuickStep(quick);
      else if(pick >= 0)
        {
         int step = BackfillStep(pick);
         if(step == 1)
            g_series[pick].backfilled = true;
         else if(step < 0)
           {
            g_series[pick].bf_tries++;
            if(g_series[pick].bf_tries >= 40)
               g_bf_series = -1;   // given up on this one: let the next symbol go
           }
        }
     }
   StepJobs();
   ExportStatus();
   ExportSymbols();
   static int shown = -1;
   if(synced != shown)
     {
      Comment("DegenViewFileBridge\n", synced, " of ", ArraySize(g_series), " symbols sent");
      shown = synced;
     }
   // The economic calendar: 10 s after start, then every minute (actual values come in live).
   static uint calendar_at = 0;
   static bool calendar_started = false;
   if(!calendar_started)
     {
      calendar_at = GetTickCount() - 50000;
      calendar_started = true;
     }
   if(GetTickCount() - calendar_at > 60000)
     {
      calendar_at = GetTickCount();
      ExportCalendar();
     }
   // The calendar's history: looked at 30 s after start and then every hour, read a quarter
   // at a time, one every 2 s.
   static uint history_checked = 0;
   static bool history_started = false;
   static uint history_stepped = 0;
   if(!history_started)
     {
      history_checked = GetTickCount() - 3600000 + 30000;
      history_started = true;
     }
   if(GetTickCount() - history_checked > 3600000)
     {
      history_checked = GetTickCount();
      StartCalendarHistory();
     }
   if(GetTickCount() - history_stepped > 2000)
     {
      history_stepped = GetTickCount();
      StepCalendarHistory();
     }
   // Keep what was sent on disk, so a restart sends only what is missing.
   static uint flushed = 0;
   if(GetTickCount() - flushed > 60000)
     {
      GlobalVariablesFlush();
      flushed = GetTickCount();
     }
  }
//+------------------------------------------------------------------+
