# Sample-Identität: Pfad, Inhalts-Hash nur zur Wiedererkennung

Ein Sample wird über seinen Pfad identifiziert. Der Inhalts-Hash dient nur dazu, ein fehlendes Sample wiederzuerkennen, wenn eine Datei mit demselben Hash an anderer Stelle auftaucht; dann werden Favoriten, Tags und Kit-Einträge übernommen. Ein reiner Hash als Schlüssel wurde verworfen, weil er Duplikate an mehreren Orten zu einem Sample verschmilzt und jedes Hashing zur Pflicht für jede Operation macht.
