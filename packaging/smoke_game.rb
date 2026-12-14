# Writes a tiny stand-in game for checking a packaged build starts: one
# script that prints a line through Ruby's encoding support and quits.
#   ruby packaging/smoke_game.rb <dir>
require "zlib"
require "fileutils"

dir = ARGV.fetch(0)
FileUtils.mkdir_p(File.join(dir, "Data"))
File.write(File.join(dir, "Game.ini"), "[Game]\r\nTitle=Smoke test\r\n")
code = <<~RUBY
  text = "smoke ok \\u00b7 ".force_encoding(Encoding::UTF_8) + Encoding::Shift_JIS.name
  puts text
  exit
RUBY
File.binwrite(File.join(dir, "Data", "Scripts.rvdata2"), Marshal.dump([[1, "Smoke", Zlib::Deflate.deflate(code)]]))
