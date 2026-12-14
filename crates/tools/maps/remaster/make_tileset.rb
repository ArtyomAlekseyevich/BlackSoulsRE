# Writes mods/remaster/Data/Tilesets.rvdata2: the game's tilesets plus
# tileset 27, "Holy Forest (remaster)": tileset 14 (the Holy Forest's own)
# with A1, D and E replaced by the sheets crates/tools/art/remaster_forest.py
# builds, and their passage flags from RF_flags.txt. Then points the
# remastered map 010 at it.
#
# Run from the workspace root (ROOT is set by the caller):
#   RGX_EVAL="5:ROOT='$PWD'; eval(File.read(ROOT + '/crates/tools/maps/remaster/make_tileset.rb'))" \
#     target/debug/rgx-run game --frames 6
ts = load_data("Data/Tilesets.rvdata2")
t = Marshal.load(Marshal.dump(ts[14]))
t.id = 27
t.name = "Holy Forest (remaster)".dup
names = t.tileset_names.map(&:dup)
names[0] = "RF_A1"
names[7] = "RF_D"
names[8] = "RF_E"
t.tileset_names = names
f = t.flags
# A1 kind 4 (spring water) and kind 5 (waterfall) behave like the game's
# own water (kind 6) and waterfall (kind 5).
(2048 + 4 * 48...2048 + 5 * 48).each { |i| f[i] = ts[14].flags[2336] }
(2048 + 5 * 48...2048 + 6 * 48).each { |i| f[i] = ts[14].flags[2288] }
(512...1024).each { |i| f[i] = 0 }
File.readlines(ROOT + "/crates/tools/maps/remaster/RF_flags.txt").each do |l|
  i, v = l.split.map(&:to_i)
  f[i] = v
end
ts[27] = t
File.binwrite(ROOT + "/mods/remaster/Data/Tilesets.rvdata2", Marshal.dump(ts))
path = ROOT + "/mods/remaster/Data/Map010.rvdata2"
if File.exist?(path)
  m = Marshal.load(File.binread(path))
  m.tileset_id = 27
  File.binwrite(path, Marshal.dump(m))
end
"tileset 27: #{t.tileset_names.inspect}"
