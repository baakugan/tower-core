'use strict';
// I18N — UI string table (de/en). Keys are dotted; t(key, vars) interpolates {name}.
const I18N = {

  de: {
    // sizes / fonts
    'size.large': 'Groß', 'size.medium': 'Mittel', 'size.small': 'Klein',
    // relative time
    'time.just_started': 'gerade gestartet', 'time.since_min': 'seit {n} Min.',
    // background jobs
    'busy.title': 'Laufende Aufträge',
    'busy.running': 'Läuft im Hintergrund:\n{lines}\n(Klicken für Details)',
    'busy.pill': '⚙ Läuft im Hintergrund',
    'busy.open_report': 'Bericht öffnen',
    'click_to_close': 'Klicken zum Schließen', 'toast.click_to_copy': 'Klicken zum Kopieren',
    // actions menu
    'actions': 'Aktionen', 'actions.menu': '⚡ Aktionen ▾',
    // confirm dialog
    'ok': 'OK', 'cancel': 'Abbrechen',
    // conflict toast
    'conflict.reload': 'Konflikt: {msg}. Zeile wurde neu geladen.',
    // crumbs / nav
    'nav.path': 'Pfad', 'nav.back': 'Zurück', 'crumb.back_to': 'Zurück zu {title}',
    // view types + ⚙ view settings panel (views.js)
    'view.table': 'Tabelle', 'view.gallery': 'Galerie', 'view.list': 'Liste', 'view.board': 'Board',
    'view.settings': 'Ansichtseinstellungen',
    'view.new': 'Neue Ansicht', 'view.rename': 'Umbenennen', 'view.delete': 'Löschen',
    'view.duplicate': 'Duplizieren', 'view.share': 'Teilen', 'view.private': 'Privat',
    'view.group_by': 'Gruppieren nach', 'view.none': 'Keine',
    'view.sort_asc': 'Aufsteigend', 'view.sort_desc': 'Absteigend',
    'view.hide_empty': 'Leere Gruppen ausblenden',
    'view.name': 'Name', 'view.note': 'Notiz',
    // filter / condition operators (app.js CMPS)
    'op.contains': 'enthält', 'op.not_contains': 'enthält nicht', 'op.is': 'ist',
    'op.starts_with': 'beginnt mit', 'op.ends_with': 'endet mit',
    'op.is_empty': 'ist leer', 'op.is_not_empty': 'ist nicht leer',
    'op.before': 'vor', 'op.after': 'nach', 'op.on': 'am',
    // filter builder
    'filter.add': 'Filter hinzufügen', 'filter.where': 'Filter',
    'filter.match_all': 'Alle Bedingungen', 'filter.match_any': 'Mindestens eine Bedingung',
    // search quickbar
    'search.placeholder': 'Suchen … ({kb})',
    // top bar / index.html chrome
    'menu': 'Menü',
    'wiki.button_title': 'Wiki — wie {app} gebaut ist (auf etwas: Strg/⌘+Mittelklick)',
    'wiki.title': 'Wiki',
    // multi-select bar
    'sel.n_selected': '{n} ausgewählt', 'sel.delete': 'Löschen', 'sel.clear': 'Auswahl aufheben',
    // rows / table
    'row.new': 'Neuer Eintrag', 'row.deleted': 'Gelöscht', 'row.undo': 'Rückgängig',
    'rows.n': '{n} Einträge', 'rows.n_one': '1 Eintrag',
    'table.no_rows': 'Keine Einträge', 'table.loading': 'Lädt …',
    // delete confirm
    'confirm.delete_title': 'Wirklich löschen?',
    'confirm.delete_msg': '{n} Einträge wirklich löschen? Das lässt sich rückgängig machen.',
    'confirm.delete_msg_one': '1 Eintrag wirklich löschen? Das lässt sich rückgängig machen.',
    // toasts / errors
    'toast.saved': 'Gespeichert', 'toast.copied': 'Kopiert',
    'q.copied': 'In der Pipette: {token}', 'q.clip_failed': 'Pipette: Zwischenablage nicht verfügbar',
    'q.bar': 'Schnellleiste', 'q.slot_empty': 'Leer — Q auf etwas, dann hier klicken', 'q.slot_gone': '{label} — nicht mehr sichtbar (Rechtsklick leert)',
    'q.slot_bound': 'Platz {n}: {label}', 'q.slot_cleared': 'Platz {n} geleert', 'q.not_bindable': 'Nur Datensätze, Ansichten, Seiten, Seitenlinks, Aktionen und Neu-Knöpfe passen in die Schnellleiste',
    'q.linked': '{label} → {field} verknüpft', 'q.link_exists': '{label} ist schon in {field}', 'q.value_set': '{field} = {value}', 'q.action_gone': 'Aktion {label} nicht verfügbar',
    'err.login_failed': 'Name oder Passwort falsch.',
    // prefs labels (where shown)
    'pref.wiki_lang': 'Wiki-Sprache',
    // scope tags
    'scope.private': 'nur für mich', 'scope.shared': 'geteilt',
    // last-touched marker (server text, mirrored for the client tooltip)
    'meta.last_touched': 'zuletzt {actor}',
    // loader / clipboard / docs
    'aria.loading': 'Lädt', 'toast.copied_link': 'Link kopiert',
    'doc.default_name': 'Dokument',
    'doc.needs_desktop_app': '„Mit Programm öffnen“ braucht die neue Desktop-App',
    'doc.copy_opened': 'Kopie geöffnet — Änderungen bitte neu hochladen',
    'doc.open_failed': 'Öffnen fehlgeschlagen: ',
    // context menu + work tabs
    'ctx.open': 'Öffnen', 'ctx.new_tab': 'In neuem Tab öffnen', 'ctx.new_window': 'In neuem Fenster öffnen',
    'ctx.download': 'Herunterladen', 'ctx.delete': 'Löschen', 'ctx.open_with': 'Mit Programm öffnen', 'ctx.copy_link': 'Link kopieren',
    'ctx.wiki_explain': 'Im Wiki erklären', 'ctx.wiki_explain_title': 'Im Wiki erklären ({kb})',
    'hint.middle_click': 'Mittelklick', 'hint.shift_click': 'Umschalt+Klick · Mittelklick',
    'hint.double_cmd': 'Doppelklick · ⌘+Klick', 'hint.double_ctrl': 'Doppelklick · Strg+Klick',
    'tabs.max': 'Höchstens {n} Tabs pro Fenster', 'tabs.close': 'Tab schließen',
    'start': 'Start', 'history': 'History', 'search': 'Suchen',
    // sidebar footer
    'side.signed_in': 'Angemeldet: {user}', 'side.font': 'Schrift', 'side.font_size': 'Schriftgröße',
    'side.theme_toggle': 'Hell/Dunkel', 'side.logout': 'Abmelden',
    'corner.collapse': 'Eckleiste einklappen', 'corner.expand': 'Eckleiste ausklappen', 'corner.font': 'Schriftgröße', 'corner.settings': 'Einstellungen',
    'side.reload_title': 'Neu laden – neue Version holen ({kb})', 'side.reload_aria': 'Neu laden',
    // view tabs / menu
    'view.only_mine': 'Nur für mich', 'view.more': 'Weitere Ansichten',
    'view.delete_title': 'Ansicht löschen', 'view.edit': 'Ansicht bearbeiten',
    'view.save': 'Ansicht speichern', 'view.discard': 'Verwerfen', 'view.new_ok': 'Anlegen',
    'view.unpin': 'Von Startseite entfernen', 'view.pin': 'Auf Startseite',
    'view.dup_title': 'Ansicht duplizieren', 'view.copy_link': 'Link zur Ansicht kopieren',
    'view.reordered': 'Ansichten umsortiert', 'view.last_cannot_delete': 'Die letzte Ansicht kann nicht gelöscht werden',
    // bar / table
    'bar.search_placeholder': 'Suche', 'bar.trash_title': 'Papierkorb', 'new': 'Neu',
    'table.no_rows_dot': 'Keine Einträge.',
    'agg.sum': 'Summe', 'agg.count': 'Anzahl', 'agg.min': 'Min', 'agg.max': 'Max',
    'agg.filled': 'Gefüllt', 'agg.percent_filled': '% gefüllt', 'agg.empty': 'Leer',
    'agg.checked': 'Angehakt', 'agg.percent_checked': '% angehakt', 'agg.date_range': 'Zeitraum',
    'agg.sum_count_pick': 'Summe/Anzahl wählen',
    'table.no_title': 'Ohne Titel', 'table.image_view': 'Bild ansehen',
    'col.order_saved': 'Spaltenreihenfolge gespeichert', 'col.width_saved': 'Spaltenbreite gespeichert',
    // selection bar / trash / undo
    'sel.set_property': 'Eigenschaft setzen…', 'sel.restore': 'Wiederherstellen',
    'sel.to_trash': 'In den Papierkorb', 'sel.to_trash_confirm': '{n} Einträge in den Papierkorb?',
    'sel.restored': '{n} wiederhergestellt', 'sel.deleted_n': '{n} gelöscht',
    'undo.action': 'Rückgängig', 'undo.nothing': 'Nichts rückgängig zu machen',
    'undo.done': 'Rückgängig gemacht', 'undo.done_n': 'Rückgängig gemacht ({n})',
    // multi-select editors
    'ms.search': 'Suchen…', 'ms.search_or_new': 'Suchen oder neu…', 'ms.none_chosen': 'Nichts ausgewählt',
    'ms.remove': 'Entfernen', 'ms.remove_aria': '{name} entfernen',
    'ms.edit_option': 'Option bearbeiten', 'ms.edit_option_aria': 'Option {name} bearbeiten',
    'ms.delete_option': 'Option löschen', 'ms.delete_option_aria': 'Option {name} löschen',
    'ms.delete_option_confirm': 'Option „{name}“ aus „{field}“ löschen?\n{where}',
    'ms.option_deleted': 'Option „{name}“ gelöscht ({n})', 'ms.option_deleted_0': 'Option „{name}“ gelöscht',
    'ms.option_renamed': 'Option umbenannt: „{name}“', 'ms.option_renamed_n': 'Option „{old}“ → „{new}“ ({n})',
    'ms.create_option': '+ „{name}“ anlegen', 'ms.apply': 'Übernehmen', 'ms.clear': 'Leeren',
    'ms.chosen_n': '{n} gewählt', 'ms.search_target': '{singular} suchen…',
    'phone.add': '+ Nummer',
    // filter editor
    'filter.where_conj': 'Wo', 'filter.and': 'und', 'filter.or': 'oder',
    'filter.group_n': 'Gruppe ({n}. Ebene)', 'filter.remove_group': 'Gruppe entfernen',
    'filter.remove_cond': 'Bedingung entfernen', 'filter.add_cond': '+ Bedingung', 'filter.add_group': '+ Gruppe',
    'op.is_not': 'ist nicht', 'op.group_is': 'Gruppe ist', 'op.has_all': 'enthält alle',
    'op.contains_text': 'enthält Text', 'op.linked_to': 'ist verknüpft mit',
    'op.period': 'Zeitraum', 'op.from': 'ab', 'op.to': 'bis',
    'date.today': 'heute', 'date.yesterday': 'gestern', 'date.this_week': 'diese Woche',
    'date.last_week': 'letzte Woche', 'date.this_month': 'dieser Monat', 'date.last_month': 'letzter Monat',
    'date.this_year': 'dieses Jahr', 'date.last_year': 'letztes Jahr',
    'date.past_7': 'letzte 7 Tage', 'date.past_30': 'letzte 30 Tage', 'date.past_365': 'letzte 365 Tage',
    'date.next_7': 'nächste 7 Tage', 'date.next_30': 'nächste 30 Tage',
    'filter.checked': 'angehakt', 'filter.not_checked': 'nicht angehakt',
    // footer stats
    'foot.filled': 'Gefüllte', 'foot.label': 'Fußzeile · {field}',
    // detail / doc viewer
    'detail.close': 'Schließen', 'detail.deleted': 'Gelöscht',
    'delete': 'Löschen',
    'img.add_hint': '📷 Bilder hinzufügen — ziehen, einfügen ({kb}+V) oder tippen für Kamera/Fotos',
    'detail.change_link': 'Verknüpfung ändern',
    'note.write_placeholder': '<p>+ Notiz schreiben…</p>',
    'meta.created_edited': 'Erstellt {created} · geändert {edited} · Version {version}',
    'window.close_titlebar': 'Fenster bitte über die Titelleiste schließen.',
    'form.unknown': 'Formular „{id}“ ist nicht verfügbar.',
    'img.open_new_window': 'Original in neuem Fenster öffnen',
    'img.open_lab': 'Dieses Bild im Image Lab öffnen',
    'img.reorder_hint': 'auf ein anderes Bild ziehen = Reihenfolge ändern',
    'img.reordered': 'Bildreihenfolge geändert',
    'docs.add': 'Dokumente hinzufügen (oder hierher ziehen)',
    // quickbar / picker footer
    'qs.next': 'Nächster (Enter)', 'qs.close': 'Schließen (Esc)',
    // loader / clipboard / docs
    
    'doc.missing_short': 'Dokument fehlt',
    'doc.not_found': 'Dokument nicht gefunden — vielleicht entfernt.',
    'doc.open_with_app_btn': 'Mit Programm öffnen',
    'doc.to_record': 'Zum Datensatz', 'doc.fullscreen': 'Vollbild',
    'doc.sketchup_model': 'SketchUp-Modell · {name} · {size}',
    
    
    
    // context menu + work tabs
    
    
    
    
    
    
    
    // sidebar footer
    'side.font_size_sm': 'Schrift kleiner',
    'side.font_size_up': 'Schrift größer',
    
    // view tabs / menu
    
    
    
    
    
    
    // bar / table
    
    
    
    
    
    
    
    
    // selection bar / trash / undo
    
    
    
    
    
    // multi-select editors
    
    
    
    
    
    
    
    
    
    // filter editor
    
    
    
    
    
    
    
    
    
    
    
    
    // footer stats
    
    // detail / doc viewer
    
    
    
    
    
    
    
    
    
    
    
    
    // quickbar / picker footer
    
    // login page
    'login.title': 'Anmelden', 'login.user': 'Name', 'login.pass': 'Passwort',
    'login.button': 'Anmelden', 'login.app_tagline': '{app}',
    // index.html static chrome
    'index.search_placeholder': 'Suchen … ({kb})',
    'add': 'Hinzufügen',
    'agg.average': 'Durchschnitt',
    'agg.empty_groups': 'Leere',
    'agg.filled_groups': 'Gefüllte',
    'agg.maximum': 'Maximum',
    'agg.minimum': 'Minimum',
    'agg.percent_empty': '% leer',
    'board.drag_hint': 'Ziehen: Spalte verschieben',
    'board.needs_field': 'Board braucht ein Auswahl- oder Status-Feld.',
    'choose': 'wählen…',
    'col.hint': 'Klick: sortieren · Ziehen: Spalte verschieben',
    'computed': 'berechnet',
    'copy.prompt': 'Kopieren:',
    'copy.value': 'Wert kopieren',
    'crumbs.more': 'Weitere Stufen',
    'date.next_30_days': 'nächste 30 Tage',
    'date.next_7_days': 'nächste 7 Tage',
    'date.past_30_days': 'letzte 30 Tage',
    'date.past_7_days': 'letzte 7 Tage',
    'date.past_year': 'letzte 365 Tage',
    'detail.history': 'Verlauf',
    'detail.history.less': 'Weniger anzeigen',
    'detail.history.more': 'Alle anzeigen',
    'detail.in_trash': 'Im Papierkorb',
    'detail.mode_center': 'Vorschau mittig',
    'detail.mode_full': 'Ganze Seite',
    'detail.mode_side': 'Seitenvorschau rechts',
    'doc.remove_q': '„{name}“ entfernen?', 'doc.removed': 'Dokument entfernt',
    'doc.remove_title': 'Dokument entfernen',
    'doc.reorder_hint': 'auf ein anderes Dokument ziehen = Reihenfolge ändern',
    'doc.reordered': 'Dokumentreihenfolge geändert',
    'docs.added': '{n} Dokument(e) hinzugefügt',
    'docs.title': 'Dokumente',
    'docs.uploading': 'Lade {n} Dokument(e) hoch…',
    'drag.out_file': 'herausziehen = Datei (z. B. in Downloads)',
    'drag.share': 'ziehen zum Teilen (z. B. WhatsApp)',
    'edit': 'Bearbeiten',
    'err.generic': 'Fehler',
    'field.saved': '{field} gespeichert',
    'files.added': '{n} hinzugefügt',
    'files.uploading': 'Lade {n} Datei(en) hoch…',
    'find.placeholder': 'Auf Seite suchen',
    'find.prev': 'Vorheriger (Umschalt+Enter)',
    'gallery.load_more': 'Weitere {n} laden',
    'group.none': 'Ohne {name}',
    'history.more': 'Mehr laden',
    'img.cover': 'Titelbild',
    'img.cover_set': 'Titelbild gesetzt',
    'img.index': 'Bild {i}/{n}',
    'img.original': '↗ Original',
    'img.remove_q': 'Bild entfernen?',
    'img.removed': 'Bild entfernt',
    'img.set_cover': 'Als Titelbild',
    'info.stats': '{rows} Zeilen · {server} ms Server · {total} ms gesamt',
    'info.trash': ' · Papierkorb',
    'load.failed': 'Konnte nicht geladen werden.',
    'offline.badge': 'Offline · Stand {time}',
    'offline.title': 'Server nicht erreichbar: zuletzt geladene Daten, nur lesen. Speichern geht wieder, sobald der Server antwortet.',
    'offline.no_save': 'Offline – nichts gespeichert.',
    'offline.not_cached': 'Offline – nicht zwischengespeichert (vorher nie geöffnet).',
    'update.ready': 'Neue Version bereit.', 'update.reload': 'Neu laden',
    'rowtable.missing': '{n} nicht gefunden (gelöscht oder im Papierkorb): {ids}',
    'more.n': '+ {n} weitere',
    'move.down': 'nach unten',
    'move.up': 'nach oben',
    'ms.color': 'Farbe',
    'ms.status_color_only': 'Status-Optionen: nur Farbe',
    'name.prompt': '{singular} – Name',
    'note.autosave_hint': 'speichert beim Klick daneben',
    'note.edit': 'Notiz bearbeiten',
    'note.empty': '<p class="muted">Keine Notiz.</p>',
    'note.markdown': 'Notiz (Markdown)',
    'note.mode_read': 'Lesen — Textauswahl bleibt erhalten',
    'opt.drag_sort': 'Ziehen zum Sortieren',
    'opt.unused': 'Sie wird nirgends verwendet.',
    'opt.used_in': 'Sie wird aus {n} {noun} entfernt.',
    'orient.landscape': ' quer',
    'orient.portrait': ' hoch',
    'orient.square': ' quadratisch',
    'qs.database': 'Datenbank',
    'qs.module': 'Modul',
    'qs.placeholder': 'Suchen … ({kb})',
    'qs.tool': 'Werkzeug',
    'qs.view': 'Ansicht · {label}',
    'read': 'Lesen',
    'rel.search': '{noun} suchen…',
    'row.changed_by': '{actor} hat diesen Eintrag geändert',
    'row.created': '{singular} angelegt',
    'row.restored': 'Wiederhergestellt',
    'row.trashed': 'In den Papierkorb verschoben.',
    'save': 'Speichern',
    'sel.set_n': '{n} × {field} gesetzt',
    'sel.to_trash_q': 'In den Papierkorb?',
    'side.pinned': 'An die Seitenleiste angeheftet',
    'side.unpinned': 'Von der Seitenleiste gelöst',
    'sort': 'Sortierung',
    'sort.add': '+ Sortierung',
    'sort.asc': 'aufsteigend',
    'sort.desc': 'absteigend',
    'start.empty': 'Noch nichts auf der Startseite. Eine Ansicht öffnen → ⚙ → „Auf Startseite“.',
    'start.modules': 'Module',
    'door.settings': 'Einstellungen', 'door.icon': 'Symbol', 'door.icon_upload': 'Bild hochladen…', 'door.icon_reset': 'Standardsymbol',
    'door.icon_hint': 'PNG, JPEG, GIF oder WebP — auch per Drag & Drop hierher. Wird in ein Quadrat eingepasst und gilt für alle Benutzer.', 'door.close': 'Schließen',
    'settings.title': 'Einstellungen', 'settings.all': 'Alle Einstellungen…', 'settings.general': 'Allgemein', 'settings.doors': 'Module',
    'settings.doors_hint': 'Das Symbol jedes Moduls — Bild hochladen oder eine Datei auf die Zeile ziehen (PNG, JPEG, GIF oder WebP, wird in ein Quadrat eingepasst). Gilt für alle Benutzer; Rechtsklick auf ein Modul öffnet seine Einstellungen direkt.',
    'settings.icons': 'Symbole', 'settings.icons_hint': 'Symbole, die Module auf ihren Seiten zeigen — Bild hochladen oder eine Datei auf die Zeile ziehen (PNG, JPEG, GIF oder WebP, wird in ein Quadrat eingepasst). Gilt für alle Benutzer.',
    'start.pinned': 'Auf der Startseite',
    'start.unpinned': 'Von der Startseite entfernt',
    'tab': 'Tab',
    'table.trash_empty': 'Papierkorb ist leer.',
    'tabs.new': 'Neuer Tab',
    'view.all': 'Alle anzeigen →',
    'view.more_compact': '+{n} ▾',
    'view.more_n': '{n} weitere Ansichten',
    'view.more_tabs': '{n} weitere ▾',
    'view.private_hint': 'Nur du siehst diese Ansicht als Tab; ohne Haken sehen sie alle.',
    'view.saved': 'Ansicht gespeichert',
    'widget.as_card': 'Als Karte anzeigen',
    'widget.inline': 'Inline anzeigen',
    'widget.limit_label': 'Max. Einträge',
    'widget.limit_title': 'Maximale Anzahl Einträge im Widget',
    'widget.settings': 'Widget-Einstellungen',
    'widget.side_pin': 'An Seitenleiste anheften',
    'widget.side_unpin': 'Von Seitenleiste lösen',
    'widget.start_remove': 'Von Startseite entfernen',
    'mcp.base': 'MCP: Agents erreichen diese Daten über die allgemeinen Tools (find, get, create, update)',
    'mcp.plus': 'MCP+: eigene MCP-Tools des Moduls, dazu die allgemeinen (find, get, create, update)',
    'xray.meta': 'Alt-View · {ek} #{id} · Version {version} · {images} Bilder · {docs} Dokumente',
    'xray.wiki_hint': '\n→ Wiki: {kb}',
    // views.js sweep (ADR 0018)
    'back': 'Zurück',
    'color.default': 'Standard', 'color.gray': 'Grau', 'color.brown': 'Braun', 'color.orange': 'Orange',
    'color.yellow': 'Gelb', 'color.green': 'Grün', 'color.blue': 'Blau', 'color.purple': 'Lila', 'color.pink': 'Pink', 'color.red': 'Rot',
    'chart.name': 'Diagramm', 'chart.notion_note': 'Notion-Diagramm – wird als Tabelle angezeigt. Unter Layout → Diagramm neu aufbauen.',
    // chart layout (chart.js)
    'view.chart': 'Diagramm', 'chart.type': 'Diagrammtyp', 'chart.t_bar': 'Säulen', 'chart.t_hbar': 'Balken',
    'chart.t_line': 'Linie', 'chart.t_donut': 'Ring', 'chart.t_number': 'Zahl', 'chart.x_axis': 'X-Achse',
    'chart.y_axis': 'Y-Achse', 'chart.each_slice': 'Jedes Segment', 'chart.what': 'Was anzeigen',
    'chart.none_x': 'Keine (alles in einem)', 'chart.bucket': 'Einteilung', 'chart.by_minute': 'Minute', 'chart.by_hour': 'Stunde', 'chart.by_day': 'Tag',
    'chart.by_week': 'Woche', 'chart.by_month': 'Monat', 'chart.by_year': 'Jahr', 'chart.by_hour_of_day': 'Tageszeit (Stunde)',
    'chart.by_weekday': 'Wochentag', 'chart.range': 'Zeitraum', 'chart.r_all': 'Gesamter Zeitraum', 'chart.r_today': 'Heute',
    'chart.r_yesterday': 'Gestern', 'chart.r_last_24h': 'Letzte 24 Stunden', 'chart.r_last_7d': 'Letzte 7 Tage',
    'chart.r_last_30d': 'Letzte 30 Tage', 'chart.r_this_week': 'Diese Woche', 'chart.r_this_month': 'Dieser Monat',
    'chart.r_this_year': 'Dieses Jahr', 'chart.ends_at': 'Endet am (Zeitspanne)', 'chart.sort': 'Sortierung',
    'chart.s_value_asc': 'Wert aufsteigend', 'chart.s_value_desc': 'Wert absteigend', 'chart.omit_zero': 'Nullwerte ausblenden',
    'chart.visible': 'Sichtbare Gruppen', 'chart.count': 'Anzahl', 'chart.time': 'Zeit (Minuten)', 'chart.agg': 'Berechnung',
    'chart.a_avg': 'Durchschnitt', 'chart.a_median': 'Median', 'chart.group_by': 'Gruppieren nach',
    'chart.cumulative': 'Kumulativ', 'chart.per_day': 'Durchschnitt pro Tag', 'chart.style': 'Stil', 'chart.color': 'Farbe',
    'chart.c_auto': 'Automatisch', 'chart.c_colorful': 'Bunt', 'chart.height': 'Höhe', 'chart.h_xl': 'Sehr groß',
    'chart.grid': 'Gitterlinien', 'chart.g_h': 'Horizontal', 'chart.g_v': 'Vertikal', 'chart.g_both': 'Beide',
    'chart.axis_names': 'Achsennamen', 'chart.labels': 'Datenbeschriftung', 'chart.legend': 'Legende',
    'chart.legend_toggle': 'Klick blendet aus / ein', 'chart.smooth': 'Geglättete Linie', 'chart.gradient': 'Fläche mit Verlauf',
    'chart.center_value': 'Wert in der Mitte', 'chart.color_by_value': 'Nach Wert einfärben',
    'chart.download_svg': 'Als SVG herunterladen',
    'chart.truncated': 'Mehr als 20 000 Zeilen – nur die ersten sind gezählt. Zeitraum oder Filter eingrenzen.',
    'chart.empty': 'Keine Daten in diesem Zeitraum.', 'chart.drill_n': '{n} Zeilen', 'chart.drill_close': 'Schließen',
    'view.name_title': 'Name der Ansicht', 'view.layout': 'Layout', 'view.properties': 'Eigenschaften',
    'view.props_visible': '{n} sichtbar', 'view.group': 'Gruppierung', 'view.sub_group': 'Untergruppierung',
    'view.cond_color': 'Bedingte Farbe', 'view.colors_n': '{n} Regeln', 'view.colors_one': '1 Regel',
    'view.all_views': 'Alle Ansichten', 'view.only_mine_title': 'Nur für dich sichtbar', 'view.sub_group_by': 'Untergruppieren nach',
    'layout.wrap_text': 'Text umbrechen', 'wrap.all': 'Alle', 'layout.frozen_cols': 'Fixierte Spalten',
    'layout.cols_one': '1 Spalte', 'layout.cols_n': '{n} Spalten', 'layout.card_preview': 'Kartenvorschau',
    'layout.page_content': 'Seiteninhalt', 'layout.card_size': 'Kartengröße', 'layout.fit_image': 'Bild einpassen',
    'layout.spoil': 'Verfall',
    'layout.open_in': 'Seiten öffnen in',
    'open.side': 'Seitenvorschau rechts', 'open.center': 'Vorschau mittig', 'open.full': 'Ganze Seite',
    'props.hint': 'Haken = sichtbar. Ziehen oder ↑ ändert die Reihenfolge.',
    'filter.hint': 'Gruppen lassen sich bis zu 3 Ebenen tief verschachteln.',
    'groups.show_all': 'Alle einblenden', 'groups.hide_all': 'Alle ausblenden', 'groups.drag_hint': 'Ziehen ändert die Reihenfolge der Gruppen.',
    'group.date_by': 'Datum gruppieren nach', 'date.day': 'Tag', 'date.month': 'Monat', 'date.year': 'Jahr',
    'group.dir': 'Reihenfolge der Gruppen', 'group.color_cols': 'Spalten einfärben', 'group.visible': 'Sichtbare Gruppen',
    'sub.need_group': 'Zuerst unter „Gruppierung“ eine Gruppe wählen.',
    'sub.board_hint': 'Teilt das Board in Zeilen (Swimlanes).', 'sub.hint': 'Zweite Ebene innerhalb jeder Gruppe; einzeln einklappbar.',
    'sub.visible': 'Sichtbare Untergruppen',
    'color.hint': 'Färbt Zeilen (Tabelle, Liste) und Karten (Galerie, Board). Die erste zutreffende Regel gilt.',
    'view.grey_out': 'Ausgrauen', 'mute.hint': 'Zeilen und Karten, auf die die Bedingung zutrifft, werden in jeder Ansicht ausgegraut (z. B. pausiert, verkauft).', 'mute.add': '+ Bedingung', 'mute.remove': 'Ausgrauen entfernen',
    'view.tip': 'Tooltip', 'view.tip_title': 'Welche Eigenschaft der Tooltip in dieser Ansicht zeigt', 'view.off': 'Aus',
    'color.rule_n': 'Regel {n}', 'color.delete_rule': 'Regel löschen', 'color.add': '+ Farbregel',
    'views.hint': 'Ziehen oder ↑/↓ ändert die Reihenfolge der Tabs. Klick öffnet die Ansicht.',
    'views.new': '+ Neue Ansicht', 'view.duplicate_copy': '{name} (Kopie)', 'view.duplicated': 'Ansicht dupliziert',
    'view.created': 'Ansicht „{name}“ angelegt', 'view.renamed': 'Ansicht „{name}“ umbenannt',
    'view.link_prompt': 'Link zur Ansicht:', 'view.link_copied': 'Link zur Ansicht kopiert',
    'view.delete_confirm': 'Ansicht „{name}“ löschen?', 'view.deleted': 'Ansicht „{name}“ gelöscht',
    // Image Lab tool labels (shared mod-lab module)
    'lab.tool.freisteller': 'Freisteller', 'lab.tool.bearbeiten': 'Bearbeiten', 'lab.tool.umfaerben': 'Umfärben',
    'lab.tool.factorize': 'Faktorisieren',
  },
  en: {
    'size.large': 'Large', 'size.medium': 'Medium', 'size.small': 'Small',
    'time.just_started': 'just started', 'time.since_min': 'running {n} min',
    'busy.title': 'Running jobs',
    'busy.running': 'Running in background:\n{lines}\n(Click for details)',
    'busy.pill': '⚙ Running in background',
    'busy.open_report': 'Open report',
    'click_to_close': 'Click to close', 'toast.click_to_copy': 'Click to copy',
    'actions': 'Actions', 'actions.menu': '⚡ Actions ▾',
    'ok': 'OK', 'cancel': 'Cancel',
    'conflict.reload': 'Conflict: {msg}. The row was reloaded.',
    'nav.path': 'Path', 'nav.back': 'Back', 'crumb.back_to': 'Back to {title}',
    'view.table': 'Table', 'view.gallery': 'Gallery', 'view.list': 'List', 'view.board': 'Board',
    'view.settings': 'View settings',
    'view.new': 'New view', 'view.rename': 'Rename', 'view.delete': 'Delete',
    'view.duplicate': 'Duplicate', 'view.share': 'Share', 'view.private': 'Private',
    'view.group_by': 'Group by', 'view.none': 'None',
    'view.sort_asc': 'Ascending', 'view.sort_desc': 'Descending',
    'view.hide_empty': 'Hide empty groups',
    'view.name': 'Name', 'view.note': 'Note',
    'op.contains': 'contains', 'op.not_contains': 'doesn’t contain', 'op.is': 'is',
    'op.starts_with': 'starts with', 'op.ends_with': 'ends with',
    'op.is_empty': 'is empty', 'op.is_not_empty': 'is not empty',
    'op.before': 'before', 'op.after': 'after', 'op.on': 'on',
    'filter.add': 'Add filter', 'filter.where': 'Filter',
    'filter.match_all': 'All conditions', 'filter.match_any': 'At least one condition',
    'search.placeholder': 'Search … ({kb})',
    'menu': 'Menu',
    'wiki.button_title': 'Wiki — how {app} is built (on something: Ctrl/⌘+middle-click)',
    'wiki.title': 'Wiki',
    'sel.n_selected': '{n} selected', 'sel.delete': 'Delete', 'sel.clear': 'Clear selection',
    'row.new': 'New entry', 'row.deleted': 'Deleted', 'row.undo': 'Undo',
    'rows.n': '{n} entries', 'rows.n_one': '1 entry',
    'table.no_rows': 'No entries', 'table.loading': 'Loading …',
    'confirm.delete_title': 'Really delete?',
    'confirm.delete_msg': 'Really delete {n} entries? This can be undone.',
    'confirm.delete_msg_one': 'Really delete 1 entry? This can be undone.',
    'toast.saved': 'Saved', 'toast.copied': 'Copied',
    'q.copied': 'In the pipette: {token}', 'q.clip_failed': 'Pipette: clipboard not available',
    'q.bar': 'Quickbar', 'q.slot_empty': 'Empty — Q on something, then click here', 'q.slot_gone': '{label} — no longer visible (right-click clears)',
    'q.slot_bound': 'Slot {n}: {label}', 'q.slot_cleared': 'Slot {n} cleared', 'q.not_bindable': 'Only records, views, pages, page links, actions and New buttons fit in the quickbar',
    'q.linked': '{label} → {field} linked', 'q.link_exists': '{label} is already in {field}', 'q.value_set': '{field} = {value}', 'q.action_gone': 'Action {label} not available',
    'err.login_failed': 'Wrong name or password.',
    'pref.wiki_lang': 'Wiki language',
    'scope.private': 'only for me', 'scope.shared': 'shared',
    'meta.last_touched': 'last touched by {actor}',
    'aria.loading': 'Loading', 'toast.copied_link': 'Link copied',
    'doc.default_name': 'Document',
    'doc.needs_desktop_app': '"Open with program" needs the new desktop app',
    'doc.copy_opened': 'Copy opened — please re-upload changes',
    'doc.open_failed': 'Failed to open: ',
    'ctx.open': 'Open', 'ctx.new_tab': 'Open in new tab', 'ctx.new_window': 'Open in new window',
    'ctx.download': 'Download', 'ctx.delete': 'Delete', 'ctx.open_with': 'Open with program', 'ctx.copy_link': 'Copy link',
    'ctx.wiki_explain': 'Explain in the Wiki', 'ctx.wiki_explain_title': 'Explain in the Wiki ({kb})',
    'hint.middle_click': 'Middle click', 'hint.shift_click': 'Shift+click · middle click',
    'hint.double_cmd': 'Double click · ⌘+click', 'hint.double_ctrl': 'Double click · Ctrl+click',
    'tabs.max': 'At most {n} tabs per window', 'tabs.close': 'Close tab',
    'start': 'Start', 'history': 'History', 'search': 'Search',
    'side.signed_in': 'Signed in: {user}', 'side.font': 'Font', 'side.font_size': 'Font size',
    'side.theme_toggle': 'Light/Dark', 'side.logout': 'Sign out',
    'corner.collapse': 'Fold the corner panel', 'corner.expand': 'Unfold the corner panel', 'corner.font': 'Font size', 'corner.settings': 'Settings',
    'side.reload_title': 'Reload – fetch new version ({kb})', 'side.reload_aria': 'Reload',
    'view.only_mine': 'Only for me', 'view.more': 'More views',
    'view.delete_title': 'Delete view', 'view.edit': 'Edit view',
    'view.save': 'Save view', 'view.discard': 'Discard', 'view.new_ok': 'Create',
    'view.unpin': 'Remove from start page', 'view.pin': 'Pin to start page',
    'view.dup_title': 'Duplicate view', 'view.copy_link': 'Copy view link',
    'view.reordered': 'Views reordered', 'view.last_cannot_delete': 'The last view cannot be deleted',
    'bar.search_placeholder': 'Search', 'bar.trash_title': 'Trash', 'new': 'New',
    'table.no_rows_dot': 'No entries.',
    'agg.sum': 'Sum', 'agg.count': 'Count', 'agg.min': 'Min', 'agg.max': 'Max',
    'agg.filled': 'Filled', 'agg.percent_filled': '% filled', 'agg.empty': 'Empty',
    'agg.checked': 'Checked', 'agg.percent_checked': '% checked', 'agg.date_range': 'Period',
    'agg.sum_count_pick': 'Choose sum/count',
    'table.no_title': 'Untitled', 'table.image_view': 'View image',
    'col.order_saved': 'Column arrangement saved', 'col.width_saved': 'Column width saved',
    'sel.set_property': 'Set property…', 'sel.restore': 'Restore',
    'sel.to_trash': 'Move to trash', 'sel.to_trash_confirm': 'Move {n} entries to trash?',
    'sel.restored': '{n} restored', 'sel.deleted_n': '{n} deleted',
    'undo.action': 'Undo', 'undo.nothing': 'Nothing to undo',
    'undo.done': 'Undone', 'undo.done_n': 'Undone ({n})',
    'ms.search': 'Search…', 'ms.search_or_new': 'Search or create new…', 'ms.none_chosen': 'Nothing selected',
    'ms.remove': 'Remove', 'ms.remove_aria': 'remove {name}',
    'ms.edit_option': 'Edit option', 'ms.edit_option_aria': 'edit option {name}',
    'ms.delete_option': 'Delete option', 'ms.delete_option_aria': 'delete option {name}',
    'ms.delete_option_confirm': 'Delete option "{name}" from "{field}"?\n{where}',
    'ms.option_deleted': 'Option "{name}" deleted ({n})', 'ms.option_deleted_0': 'Option "{name}" deleted',
    'ms.option_renamed': 'Option renamed: "{name}"', 'ms.option_renamed_n': 'Option "{old}" → "{new}" ({n})',
    'ms.create_option': '+ Create "{name}"', 'ms.apply': 'Apply', 'ms.clear': 'Clear',
    'ms.chosen_n': '{n} chosen', 'ms.search_target': 'Search {singular}…',
    'phone.add': '+ Number',
    'filter.where_conj': 'Where', 'filter.and': 'and', 'filter.or': 'or',
    'filter.group_n': 'Group (level {n})', 'filter.remove_group': 'Remove group',
    'filter.remove_cond': 'Remove condition', 'filter.add_cond': '+ Condition', 'filter.add_group': '+ Group',
    'op.is_not': 'is not', 'op.group_is': 'group is', 'op.has_all': 'contains all',
    'op.contains_text': 'contains text', 'op.linked_to': 'linked to',
    'op.period': 'period', 'op.from': 'from', 'op.to': 'until',
    'date.today': 'today', 'date.yesterday': 'yesterday', 'date.this_week': 'this week',
    'date.last_week': 'last week', 'date.this_month': 'this month', 'date.last_month': 'last month',
    'date.this_year': 'this year', 'date.last_year': 'last year',
    'date.past_7': 'past 7 days', 'date.past_30': 'past 30 days', 'date.past_365': 'past 365 days',
    'date.next_7': 'next 7 days', 'date.next_30': 'next 30 days',
    'filter.checked': 'checked', 'filter.not_checked': 'not checked',
    'foot.filled': 'Filled', 'foot.label': 'Footer · {field}',
    'detail.close': 'Close', 'detail.deleted': 'Deleted',
    'delete': 'Delete',
    'img.add_hint': '📷 Add images — drag, paste ({kb}+V) or tap for camera/photos',
    'detail.change_link': 'Change link',
    'note.write_placeholder': '<p>+ Write a note…</p>',
    'meta.created_edited': 'Created {created} · edited {edited} · version {version}',
    'window.close_titlebar': 'Please close the window via the title bar.',
    'form.unknown': 'Form "{id}" is not available.',
    'img.open_new_window': 'Open original in new window',
    'img.open_lab': 'Open this image in Image Lab',
    'img.reorder_hint': 'drag onto another image = change the sequence',
    'img.reordered': 'Image sequence changed',
    'docs.add': 'Add documents (or drag here)',
    'qs.next': 'Next (Enter)', 'qs.close': 'Close (Esc)',
    
    'doc.missing_short': 'Document missing',
    'doc.not_found': 'Document not found — perhaps removed.',
    'doc.open_with_app_btn': 'Open with program',
    'doc.to_record': 'To record', 'doc.fullscreen': 'Fullscreen',
    'doc.sketchup_model': 'SketchUp model · {name} · {size}',
    
    
    
    
    
    
    
    
    
    
    'side.font_size_sm': 'Smaller text',
    'side.font_size_up': 'Larger text',
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    'login.title': 'Sign in', 'login.user': 'Name', 'login.pass': 'Password',
    'login.button': 'Sign in', 'login.app_tagline': '{app}',
    'index.search_placeholder': 'Search … ({kb})',
    'add': 'Add',
    'agg.average': 'Average',
    'agg.empty_groups': 'Empty',
    'agg.filled_groups': 'Filled',
    'agg.maximum': 'Maximum',
    'agg.minimum': 'Minimum',
    'agg.percent_empty': '% empty',
    'board.drag_hint': 'Drag: move column',
    'board.needs_field': 'Board needs a select or status field.',
    'choose': 'choose…',
    'col.hint': 'Click: sort · drag: move column',
    'computed': 'computed',
    'copy.prompt': 'Copy:',
    'copy.value': 'Copy value',
    'crumbs.more': 'More levels',
    'date.next_30_days': 'next 30 days',
    'date.next_7_days': 'next 7 days',
    'date.past_30_days': 'last 30 days',
    'date.past_7_days': 'last 7 days',
    'date.past_year': 'last 365 days',
    'detail.history': 'History',
    'detail.history.less': 'Show less',
    'detail.history.more': 'Show all',
    'detail.in_trash': 'In trash',
    'detail.mode_center': 'Centered preview',
    'detail.mode_full': 'Full page',
    'detail.mode_side': 'Side preview',
    'doc.remove_q': 'Remove “{name}”?', 'doc.removed': 'Document removed',
    'doc.remove_title': 'Remove document',
    'doc.reorder_hint': 'drag onto another document = change the sequence',
    'doc.reordered': 'Document sequence changed',
    'docs.added': '{n} document(s) added',
    'docs.title': 'Documents',
    'docs.uploading': 'Uploading {n} document(s)…',
    'drag.out_file': 'drag out = file (e.g. to Downloads)',
    'drag.share': 'drag to share (e.g. WhatsApp)',
    'edit': 'Edit',
    'err.generic': 'Error',
    'field.saved': '{field} saved',
    'files.added': '{n} added',
    'files.uploading': 'Uploading {n} file(s)…',
    'find.placeholder': 'Find on page',
    'find.prev': 'Previous (Shift+Enter)',
    'gallery.load_more': 'Load {n} more',
    'group.none': 'No {name}',
    'history.more': 'Load more',
    'img.cover': 'Cover',
    'img.cover_set': 'Cover set',
    'img.index': 'Image {i}/{n}',
    'img.original': '↗ Original',
    'img.remove_q': 'Remove image?',
    'img.removed': 'Image removed',
    'img.set_cover': 'Set as cover',
    'info.stats': '{rows} rows · {server} ms server · {total} ms total',
    'info.trash': ' · Trash',
    'load.failed': 'Could not be loaded.',
    'offline.badge': 'Offline · as of {time}',
    'offline.title': 'Server unreachable: last loaded data, read-only. Saving works again as soon as the server answers.',
    'offline.no_save': 'Offline – nothing saved.',
    'offline.not_cached': 'Offline – not cached (never opened before).',
    'update.ready': 'New version ready.', 'update.reload': 'Reload',
    'rowtable.missing': '{n} not found (deleted or in trash): {ids}',
    'more.n': '+ {n} more',
    'move.down': 'move down',
    'move.up': 'move up',
    'ms.color': 'Color',
    'ms.status_color_only': 'Status options: color only',
    'name.prompt': '{singular} – name',
    'note.autosave_hint': 'saves on clicking next to it',
    'note.edit': 'Edit note',
    'note.empty': '<p class="muted">No note.</p>',
    'note.markdown': 'Note (Markdown)',
    'note.mode_read': 'Read — selecting text stays safe',
    'opt.drag_sort': 'Drag to sort',
    'opt.unused': 'It is not used anywhere.',
    'opt.used_in': 'It will be removed from {n} {noun}.',
    'orient.landscape': ' landscape',
    'orient.portrait': ' portrait',
    'orient.square': ' square',
    'qs.database': 'Database',
    'qs.module': 'Module',
    'qs.placeholder': 'Search … ({kb})',
    'qs.tool': 'Tool',
    'qs.view': 'View · {label}',
    'read': 'Read',
    'rel.search': 'search {noun}…',
    'row.changed_by': '{actor} changed this entry',
    'row.created': '{singular} created',
    'row.restored': 'Restored',
    'row.trashed': 'Moved to trash.',
    'save': 'Save',
    'sel.set_n': '{n} × {field} set',
    'sel.to_trash_q': 'Move to trash?',
    'side.pinned': 'Pinned to sidebar',
    'side.unpinned': 'Unpinned from sidebar',
    'sort': 'Sorting',
    'sort.add': '+ Sort',
    'sort.asc': 'ascending',
    'sort.desc': 'descending',
    'start.empty': 'Nothing on the start page yet. Open a view → ⚙ → “Pin to start page”.',
    'start.modules': 'Modules',
    'door.settings': 'Settings', 'door.icon': 'Icon', 'door.icon_upload': 'Upload image…', 'door.icon_reset': 'Default icon',
    'door.icon_hint': 'PNG, JPEG, GIF or WebP — or drop a file here. Fitted into a square; applies for every user.', 'door.close': 'Close',
    'settings.title': 'Settings', 'settings.all': 'All settings…', 'settings.general': 'General', 'settings.doors': 'Modules',
    'settings.doors_hint': 'Each module\'s icon — upload an image or drop a file on its row (PNG, JPEG, GIF or WebP, fitted into a square). Applies for every user; right-click a module to open its settings directly.',
    'settings.icons': 'Icons', 'settings.icons_hint': 'Icons that modules show on their pages — upload an image or drop a file on its row (PNG, JPEG, GIF or WebP, fitted into a square). Applies for every user.',
    'start.pinned': 'On start page',
    'start.unpinned': 'Removed from start page',
    'tab': 'Tab',
    'table.trash_empty': 'Trash is empty.',
    'tabs.new': 'New tab',
    'view.all': 'Show all →',
    'view.more_compact': '+{n} ▾',
    'view.more_n': '{n} more views',
    'view.more_tabs': '{n} more ▾',
    'view.private_hint': 'Only you see this view as a tab; without the check everyone sees it.',
    'view.saved': 'View saved',
    'widget.as_card': 'Show as card',
    'widget.inline': 'Show inline',
    'widget.limit_label': 'Max. entries',
    'widget.limit_title': 'Maximum number of entries in the widget',
    'widget.settings': 'Widget settings',
    'widget.side_pin': 'Pin to sidebar',
    'widget.side_unpin': 'Unpin from sidebar',
    'widget.start_remove': 'Remove from start page',
    'mcp.base': 'MCP: agents reach this data through the generic tools (find, get, create, update)',
    'mcp.plus': 'MCP+: the module\'s own MCP tools, plus the generic ones (find, get, create, update)',
    'xray.meta': 'Alt-View · {ek} #{id} · version {version} · {images} images · {docs} documents',
    'xray.wiki_hint': '\n→ Wiki: {kb}',
    // views.js sweep (ADR 0018)
    'back': 'Back',
    'color.default': 'Default', 'color.gray': 'Gray', 'color.brown': 'Brown', 'color.orange': 'Orange',
    'color.yellow': 'Yellow', 'color.green': 'Green', 'color.blue': 'Blue', 'color.purple': 'Purple', 'color.pink': 'Pink', 'color.red': 'Red',
    'chart.name': 'Chart', 'chart.notion_note': 'Notion chart – shown as a table. Rebuild it under Layout → Chart.',
    // chart layout (chart.js)
    'view.chart': 'Chart', 'chart.type': 'Chart type', 'chart.t_bar': 'Vertical bar', 'chart.t_hbar': 'Horizontal bar',
    'chart.t_line': 'Line', 'chart.t_donut': 'Donut', 'chart.t_number': 'Number', 'chart.x_axis': 'X axis',
    'chart.y_axis': 'Y axis', 'chart.each_slice': 'Each slice', 'chart.what': 'What to show', 'chart.none_x': 'None (all in one)',
    'chart.bucket': 'Bucket', 'chart.by_minute': 'Minute', 'chart.by_hour': 'Hour', 'chart.by_day': 'Day', 'chart.by_week': 'Week', 'chart.by_month': 'Month',
    'chart.by_year': 'Year', 'chart.by_hour_of_day': 'Hour of day', 'chart.by_weekday': 'Weekday', 'chart.range': 'Range',
    'chart.r_all': 'All time', 'chart.r_today': 'Today', 'chart.r_yesterday': 'Yesterday', 'chart.r_last_24h': 'Last 24 hours',
    'chart.r_last_7d': 'Last 7 days', 'chart.r_last_30d': 'Last 30 days', 'chart.r_this_week': 'This week',
    'chart.r_this_month': 'This month', 'chart.r_this_year': 'This year', 'chart.ends_at': 'Ends at (time span)',
    'chart.sort': 'Sort', 'chart.s_value_asc': 'Value ascending', 'chart.s_value_desc': 'Value descending',
    'chart.omit_zero': 'Omit zero values', 'chart.visible': 'Visible groups', 'chart.count': 'Count',
    'chart.time': 'Time (minutes)', 'chart.agg': 'Aggregation', 'chart.a_avg': 'Average', 'chart.a_median': 'Median',
    'chart.group_by': 'Group by', 'chart.cumulative': 'Cumulative', 'chart.per_day': 'Average per day', 'chart.style': 'Style',
    'chart.color': 'Colour', 'chart.c_auto': 'Auto', 'chart.c_colorful': 'Colourful', 'chart.height': 'Height',
    'chart.h_xl': 'Extra large', 'chart.grid': 'Grid lines', 'chart.g_h': 'Horizontal', 'chart.g_v': 'Vertical',
    'chart.g_both': 'Both', 'chart.axis_names': 'Axis names', 'chart.labels': 'Data labels', 'chart.legend': 'Legend',
    'chart.legend_toggle': 'Click to hide / show', 'chart.smooth': 'Smooth line', 'chart.gradient': 'Gradient area',
    'chart.center_value': 'Value in centre', 'chart.color_by_value': 'Colour by value', 'chart.download_svg': 'Download SVG',
    'chart.truncated': 'More than 20,000 rows – only the first are counted. Narrow the range or the filter.',
    'chart.empty': 'No data in this range.', 'chart.drill_n': '{n} rows', 'chart.drill_close': 'Close',
    'view.name_title': 'View name', 'view.layout': 'Layout', 'view.properties': 'Properties',
    'view.props_visible': '{n} visible', 'view.group': 'Grouping', 'view.sub_group': 'Sub-grouping',
    'view.cond_color': 'Conditional color', 'view.colors_n': '{n} rules', 'view.colors_one': '1 rule',
    'view.all_views': 'All views', 'view.only_mine_title': 'Visible only to you', 'view.sub_group_by': 'Sub-group by',
    'layout.wrap_text': 'Wrap text', 'wrap.all': 'All', 'layout.frozen_cols': 'Frozen columns',
    'layout.cols_one': '1 column', 'layout.cols_n': '{n} columns', 'layout.card_preview': 'Card preview',
    'layout.page_content': 'Page content', 'layout.card_size': 'Card size', 'layout.fit_image': 'Fit image',
    'layout.spoil': 'Spoilage',
    'layout.open_in': 'Open pages in',
    'open.side': 'Page preview on the right', 'open.center': 'Preview centered', 'open.full': 'Full page',
    'props.hint': 'Check = visible. Drag or ↑ changes the sequence.',
    'filter.hint': 'Groups can be nested up to 3 levels deep.',
    'groups.show_all': 'Show all', 'groups.hide_all': 'Hide all', 'groups.drag_hint': 'Drag changes the sequence of the groups.',
    'group.date_by': 'Group date by', 'date.day': 'Day', 'date.month': 'Month', 'date.year': 'Year',
    'group.dir': 'Group sequence', 'group.color_cols': 'Color columns', 'group.visible': 'Visible groups',
    'sub.need_group': 'First choose a group under “Grouping”.',
    'sub.board_hint': 'Splits the board into rows (swimlanes).', 'sub.hint': 'Second level within each group; collapsible individually.',
    'sub.visible': 'Visible sub-groups',
    'color.hint': 'Colors rows (table, list) and cards (gallery, board). The first matching rule applies.',
    'view.grey_out': 'Grey out', 'mute.hint': 'Rows and cards matching the condition are greyed out in every layout (e.g. paused, sold).', 'mute.add': '+ Condition', 'mute.remove': 'Remove grey out',
    'view.tip': 'Tooltip', 'view.tip_title': 'Which property this view\'s record tooltip shows', 'view.off': 'Off',
    'color.rule_n': 'Rule {n}', 'color.delete_rule': 'Delete rule', 'color.add': '+ Color rule',
    'views.hint': 'Drag or ↑/↓ changes the sequence of the tabs. Click opens the view.',
    'views.new': '+ New view', 'view.duplicate_copy': '{name} (copy)', 'view.duplicated': 'View duplicated',
    'view.created': 'View “{name}” created', 'view.renamed': 'View “{name}” renamed',
    'view.link_prompt': 'Link to view:', 'view.link_copied': 'Link to view copied',
    'view.delete_confirm': 'Delete view “{name}”?', 'view.deleted': 'View “{name}” deleted',
    // Image Lab tool labels (shared mod-lab module)
    'lab.tool.freisteller': 'Cutout', 'lab.tool.bearbeiten': 'Edit', 'lab.tool.umfaerben': 'Recolor',
    'lab.tool.factorize': 'Factorize',
  },
};

const T_MISSING = new Set();

/// t(key, vars?) -> table string for S.lang (pre-bootstrap: <html lang>), {name} interpolated from vars.
function t(key, vars) {
  // `S` is app.js's `let`: before its declaration line it is in the TDZ, where even a typeof test of it throws — and app.js
  // calls t() at load (FS) before that line. Pre-bootstrap language = <html lang> (no inline script: CSP).
  let lang;
  try { lang = S.lang; } catch { /* TDZ or undefined */ }
  lang ||= document.documentElement.lang || 'de';
  let s = I18N[lang]?.[key];
  if (s == null) {
    s = I18N[lang === 'de' ? 'en' : 'de']?.[key];
    if (s == null) {
      if (!T_MISSING.has(key)) { T_MISSING.add(key); console.warn('i18n missing key:', key); }
      s = key;
    }
  }
  return vars ? s.replace(/\{(\w+)\}/g, (_, v) => vars[v] ?? `{${v}}`) : s;
}
