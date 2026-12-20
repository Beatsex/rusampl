# 04: Wiedergabe-Engine

**What to build:** Samples lassen sich abspielen und stoppen. Decoding per symphonia, Ausgabe per cpal, Callback ohne Locks und Allokationen, Device wird nach Inaktivität freigegeben und bei Bedarf wieder geöffnet.

**Blocked by:** 01

**Status:** ready-for-agent

- [x] Engine-Render-Funktion ist ohne Audio-Gerät testbar (Wiedergabe, Stop, Abbruch durch neues Sample)
- [x] Allokator-Wächter-Test schlägt bei Allokation im Callback fehl
- [x] Kommunikation über rtrb, Freigabe über basedrop oder Collector-Thread
- [x] Device wird nach kurzer Inaktivität freigegeben und beim nächsten Abspielen neu geöffnet
- [x] Samplerate- und Kanalunterschiede werden außerhalb des Callbacks angepasst
