# Finder layout in points, measured from the top left of the background.
format = "UDZO"
files = ["target/release/Sigmund.app"]
symlinks = {"Applications": "/Applications"}
background = "target/dmg-background.tiff"
window_rect = ((200, 150), (540, 350))
icon_size = 112
text_size = 14
icon_locations = {"Sigmund.app": (122, 114), "Applications": (418, 114)}
