# Text replacement for translations, applied only where text is drawn.
#
# The game's data and scripts are never altered: scripts compare names and
# read tags out of them, so a string is swapped at the last moment, when it
# is about to be put on screen. Tables come from `Translations/*.tsv` in the
# game folder or any mod, one entry per line:
#
#   source <TAB> translation <TAB> kind
#
# `\n`, `\t` and `\\` are escapes; lines starting with `#` are comments; an
# entry with an empty translation is ignored. Entries of kind `name` are also
# replaced when they appear inside longer text (such as a battle message).

module RGX
  module Translation
    # Text with none of these characters cannot need translating, which
    # keeps the cost at zero for text that is already in the target language.
    FOREIGN = /[\p{Hiragana}\p{Katakana}\p{Han}]/u

    @exact = {}
    @names = []
    @names_pattern = nil

    class << self
      attr_reader :exact

      def unescape(s)
        s.gsub(/\\([nt\\])/) { { "n" => "\n", "t" => "\t", "\\" => "\\" }[$1] }
      end

      def escape(s)
        s.gsub("\\", "\\\\\\\\").gsub("\n", "\\n").gsub("\t", "\\t")
      end

      def parse(text)
        text.each_line(chomp: true).filter_map do |line|
          next if line.empty? || line.start_with?("#")
          source, target, kind, = line.split("\t", 4)
          next if source.nil? || source.empty?
          [unescape(source), unescape(target.to_s), kind.to_s.strip]
        end
      end

      def load
        @exact = {}
        names = {}
        RGX.list("translations/").sort.each do |path|
          next unless path.downcase.end_with?(".tsv")
          data = RGX.read_file(path) or next
          parse(data.force_encoding("UTF-8").scrub).each do |source, target, kind|
            # Editor-only labels (map and event names) are never drawn in game.
            next if target.empty? || kind == "editor"
            @exact[source] = target
            names[source] = target if kind == "name" && source.size >= 2
          end
        end
        # Longest first, so a name that contains another is replaced whole.
        @names = names.sort_by { |source, _| -source.size }
        @names_pattern = @names.empty? ? nil : Regexp.union(@names.map(&:first))
        RGX.log("translation: #{@exact.size} entries, #{@names.size} names") unless @exact.empty?
      end

      def apply(text)
        return text if @exact.empty? || !text.is_a?(String)
        hit = @exact[text]
        return hit if hit
        # Menu strings are often padded with spaces; match the text inside
        # and keep the padding.
        core = text.strip
        if core.size != text.size && (hit = @exact[core])
          return text[/\A\s*/] + hit + text[/\s*\z/]
        end
        return text unless @names_pattern && text.match?(FOREIGN)
        lookup = @names.to_h
        text.gsub(@names_pattern) { |m| lookup[m] }
      end

      # Routes the game's formatted-text path (descriptions, messages, choices)
      # through the table. Called once the game's classes exist.
      def install_hooks
        return unless defined?(Window_Base) && Window_Base.method_defined?(:convert_escape_characters)
        Window_Base.prepend(Module.new do
          def convert_escape_characters(text)
            super(RGX::Translation.apply(text))
          end
        end)
      end

      # Writes the internal names an editor shows (maps, events, tilesets,
      # common events, switches, variables) that still need translating.
      def export_editor(path)
        known = {}
        RGX.list("translations/").each do |file|
          data = RGX.read_file(file) or next
          parse(data.force_encoding("UTF-8").scrub).each { |src, target, _| known[src] = target unless target.empty? }
        end
        found = {}
        add = lambda do |text, where|
          found[text] ||= where if text.is_a?(String) && text.match?(FOREIGN)
        end
        ((load_data("Data/MapInfos.rvdata2") rescue nil) || {}).each { |id, info| add.call(info.name, "Map #{id} name") }
        ((load_data("Data/Tilesets.rvdata2") rescue nil) || []).compact.each { |t| add.call(t.name, "Tileset #{t.id} name") }
        ((load_data("Data/CommonEvents.rvdata2") rescue nil) || []).compact.each { |e| add.call(e.name, "Common event #{e.id} name") }
        if (system = (load_data("Data/System.rvdata2") rescue nil))
          system.switches.each_with_index { |n, i| add.call(n, "Switch #{i}") }
          system.variables.each_with_index { |n, i| add.call(n, "Variable #{i}") }
        end
        RGX.list("data/").grep(/map\d+\.rvdata2\z/i).sort.each do |file|
          map = (load_data(file) rescue nil) or next
          map.events.each_value { |ev| add.call(ev.name, "Map #{file[/\d+/]} event #{ev.id} name") }
        end
        lines = ["# source\ttranslation\tkind\twhere (for reference)"]
        found.each { |text, where| lines << [escape(text), escape(known[text].to_s), "editor", where].join("\t") }
        File.write(path, lines.join("\n") + "\n")
        RGX.log("exported #{found.size} editor strings to #{path}")
      end

      # Writes every player-visible string that still needs translating to
      # `path`, keeping translations that already exist. `scripts` is the list
      # of [name, source] pairs, scanned for string literals.
      def export(path, scripts)
        found = {}
        add = lambda do |text, kind, where|
          return unless text.is_a?(String) && text.match?(FOREIGN)
          found[text] ||= [kind, where]
        end
        shown = %i[@name @nickname @description @message1 @message2 @message3 @message4]
        %w[Actors Classes Skills Items Weapons Armors Enemies States].each do |file|
          list = (load_data("Data/#{file}.rvdata2") rescue nil) or next
          list.compact.each do |obj|
            shown.each do |field|
              next unless obj.instance_variable_defined?(field)
              kind = field == :@name ? "name" : "text"
              add.call(obj.instance_variable_get(field), kind, "#{file} #{obj.id} #{field.to_s.delete('@')}")
            end
          end
        end
        if (system = (load_data("Data/System.rvdata2") rescue nil))
          terms = system.terms
          lists = [system.elements, system.skill_types, system.weapon_types, system.armor_types,
                   terms.basic, terms.params, terms.etypes, terms.commands]
          lists.flatten.each { |s| add.call(s, "text", "System terms") }
          add.call(system.currency_unit, "text", "System currency")
        end
        commands = lambda do |list, where|
          Array(list).each do |cmd|
            case cmd.code
            when 401 then add.call(cmd.parameters[0], "text", "#{where} message line")
            when 102 then Array(cmd.parameters[0]).each { |c| add.call(c, "text", "#{where} choice") }
            end
          end
        end
        RGX.list("data/").grep(/map\d+\.rvdata2\z/i).sort.each do |file|
          map = (load_data(file) rescue nil) or next
          id = file[/\d+/]
          add.call(map.display_name, "text", "Map #{id} display name")
          map.events.each_value do |ev|
            ev.pages.each { |page| commands.call(page.list, "Map #{id} event #{ev.id}") }
          end
        end
        ((load_data("Data/CommonEvents.rvdata2") rescue nil) || []).compact.each do |ev|
          commands.call(ev.list, "Common event #{ev.id}")
        end
        ((load_data("Data/Troops.rvdata2") rescue nil) || []).compact.each do |troop|
          troop.pages.each { |page| commands.call(page.list, "Troop #{troop.id}") }
        end
        # String literals outside comments. Many are internal tags; an entry
        # only has an effect if the game actually draws that exact string.
        scripts.each do |name, source|
          source.each_line do |line|
            line.sub(/#.*/, "").scan(/"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'/) do |a, b|
              add.call(a || b, "script", "Script #{name}")
            end
          end
        end

        lines = ["# source\ttranslation\tkind\twhere (for reference)"]
        found.each do |text, (kind, where)|
          lines << [escape(text), escape(@exact[text].to_s), kind, where].join("\t")
        end
        File.write(path, lines.join("\n") + "\n")
        counts = found.values.map(&:first).tally
        RGX.log("exported #{found.size} strings to #{path} (#{counts.map { |k, n| "#{n} #{k}" }.join(', ')})")
      end
    end
  end

  def self.translate(text)
    Translation.apply(text)
  end
end
