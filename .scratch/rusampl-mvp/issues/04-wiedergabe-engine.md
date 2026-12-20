# 04: Wiedergabe-Engine

**What to build:** Samples lassen sich abspielen und stoppen. Decoding per symphonia, Ausgabe per cpal, Callback ohne Locks und Allokationen, Device wird nach Inaktivität freigegeben und bei Bedarf wieder geöffnet.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Engine-Render-Funktion ist ohne Audio-Gerät testbar (Wiedergabe, Stop, Abbruch durch neues Sample)
- [ ] Allokator-Wächter-Test schlägt bei Allokation im Callback fehl
- [ ] Kommunikation über rtrb, Freigabe über basedrop oder Collector-Thread
- [ ] Device wird nach kurzer Inaktivität freigegeben und beim nächsten Abspielen neu geöffnet
- [ ] Samplerate- und Kanalunterschiede werden außerhalb des Callbacks angepasst
