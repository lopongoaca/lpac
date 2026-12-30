"""Ventana del DMG, para dmgbuild. El fondo lo dibuja scripts/dmg.swift."""
app = defines["app"]  # noqa: F821 (lo pone dmgbuild)
files = [(app, "lpac.app")]
symlinks = {"Applications": "/Applications"}
icon = "assets/icon.icns"
background = "assets/dmg.tiff"
format = "UDZO"
filesystem = "HFS+"
# La altura incluye la barra de título.
window_rect = ((240, 180), (620, 428))
default_view = "icon-view"
show_status_bar = show_tab_view = show_toolbar = show_pathbar = show_sidebar = False
icon_size = 128
text_size = 13
icon_locations = {"lpac.app": (155, 160), "Applications": (465, 160)}
