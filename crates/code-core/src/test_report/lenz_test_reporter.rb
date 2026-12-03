# frozen_string_literal: true

# Lenz test reporter. Lenz Code writes this file into its cache and loads it into a test run with
# `RUBYOPT="-r<this file>"` and `LENZ_TEST_REPORT=<private file>`; it appends one JSON object per line to that file
# (a start event, one event per example, a finish event) so the editor can offer a diff of a failed comparison.
#
# RUBYOPT also reaches every child Ruby process, so the file is inert unless LENZ_TEST_REPORT is set, does nothing
# until RSpec or Minitest load (both load after it), and loads only once per process. It requires nothing, ever: not a
# gem, not even json, which loaded before Bundler could conflict with the locked version and loaded later would change
# what the code under test sees. It never changes what the run prints, which formatter prints it, or the exit status:
# - RSpec gets a reporter listener, never a formatter (a formatter registered early replaces the default one);
# - Minitest gets one more reporter in its composite, whose `passed?` is always true;
# - an exception that passes through a wrapper it prepends (`assert_equal`'s among them) has the wrapper's frames
#   removed from its backtrace, so printed backtraces stay the same.
if !defined?(::LenzTestReporter) && !ENV.fetch("LENZ_TEST_REPORT", "").empty?
  module LenzTestReporter
    REPORT = ENV.fetch("LENZ_TEST_REPORT").dup.freeze
    SELF_PREFIX = "#{__FILE__}:".freeze
    ROOT = (Dir.pwd rescue "/").freeze
    ROOT_SLASH = (ROOT.end_with?("/") ? ROOT : "#{ROOT}/").freeze
    VALUE_LIMIT = 8 * 1024 * 1024 # bytes of each escaped expected/actual value
    MESSAGE_LIMIT = 1024 * 1024
    FRAME_LIMIT = 50
    READ_LIMIT = 64 # distinct project files recorded per example
    CAPTURE_LIMIT = 16 # compared values recorded per example
    STATE = :__lenz_test_reporter
    MODULE_NAME = Module.instance_method(:name)
    FRAME_RE = /\A(.+?):(\d+)(?::in [`'](.*)')?\z/m.freeze
    LOCATION_RE = /\A(.+?:\d+)(?=:in |\z)/m.freeze
    ANSI_RE = /\e\[[0-9;]*m/.freeze
    ESCAPE_RE = /["\\\x00-\x1f]/.freeze
    ESCAPES = (0..31).to_h { |c| [c.chr, format("\\u%04x", c)] }.merge(
      '"' => '\\"', "\\" => "\\\\", "\n" => "\\n", "\r" => "\\r", "\t" => "\\t", "\b" => "\\b", "\f" => "\\f"
    ).freeze

    # A string already encoded as JSON (with its quotes).
    Raw = Struct.new(:json)

    @lock = Mutex.new
    @io = nil
    @io_pid = nil
    @hooked = {}
    @examples = 0
    @failures = 0
    @started = nil
    @framework = nil

    class << self
      # --- activation -----------------------------------------------------------------------------------------

      def activate
        @trace = TracePoint.new(:class) { |tp| on_class(tp.self) }
        @trace.enable
        hook("Minitest::Assertions", ::Minitest::Assertions) if defined?(::Minitest::Assertions)
        hook("Minitest::Test", ::Minitest::Test) if defined?(::Minitest::Test)
        hook("RSpec::Matchers::MultiMatcherDiff", ::RSpec::Matchers::MultiMatcherDiff) if defined?(::RSpec::Matchers::MultiMatcherDiff)
        hook("RSpec::Core::Reporter", ::RSpec::Core::Reporter) if defined?(::RSpec::Core::Reporter)
      end

      # A class or module body opened: hook the framework's classes as they are defined. A prepended module
      # takes effect even though the class body has not defined its methods yet.
      def on_class(mod)
        name = MODULE_NAME.bind_call(mod)
        return unless name && (name.start_with?("Minitest::") || name.start_with?("RSpec::"))
        hook(name, mod)
      rescue StandardError, ScriptError
        nil
      end

      def hook(name, mod)
        return if @hooked[name]
        case name
        when "Minitest::Assertions" then mod.prepend(MinitestDiff)
        when "Minitest::Test"
          mod.prepend(MinitestLifecycle)
          ::Minitest.singleton_class.prepend(MinitestRun)
          hook_reads
        when "RSpec::Matchers::MultiMatcherDiff"
          mod.singleton_class.prepend(RSpecDiffFrom)
          mod.prepend(RSpecDiffMessage)
        when "RSpec::Core::Reporter"
          mod.prepend(RSpecReporter)
          hook_reads
        else return
        end
        @hooked[name] = true
        minitest = @hooked["Minitest::Test"] && @hooked["Minitest::Assertions"]
        rspec = @hooked["RSpec::Core::Reporter"] && @hooked["RSpec::Matchers::MultiMatcherDiff"]
        @trace.disable if (minitest || rspec) && @trace
      end

      def hook_reads
        return if @hooked[:reads]
        @hooked[:reads] = true
        IO.singleton_class.prepend(FileReads)
      end

      # Removes this file's frames from a backtrace the exception gained while passing through a wrapper. A
      # C method called by a wrapper reports the wrapper's location: that frame takes the caller's location back.
      def clean(error)
        trace = error.backtrace
        return unless trace.is_a?(Array) && trace.any? { |l| l.is_a?(String) && l.start_with?(SELF_PREFIX) }
        out = []
        i = 0
        while i < trace.size
          line = trace[i]
          unless line.is_a?(String) && line.start_with?(SELF_PREFIX)
            out << line
            i += 1
            next
          end
          at = line[LOCATION_RE, 1]
          following = trace[i + 1]
          if at && following.is_a?(String) && following[LOCATION_RE, 1] == at
            caller = trace[(i + 2)..].find { |l| !(l.is_a?(String) && l.start_with?(SELF_PREFIX)) }
            caller_at = caller.is_a?(String) ? caller[LOCATION_RE, 1] : nil
            out << "#{caller_at}#{line[at.size..]}" if caller_at
            i += 2
          else
            i += 1
          end
        end
        error.set_backtrace(out)
      rescue StandardError
        nil
      end

      # --- per-example state ----------------------------------------------------------------------------------

      def example_begin
        Thread.current.thread_variable_set(STATE, { tracking: true, reads: [], captures: [], diff: nil })
      rescue StandardError
        nil
      end

      def example_state
        Thread.current.thread_variable_get(STATE)
      rescue StandardError
        nil
      end

      def example_end
        state = example_state
        Thread.current.thread_variable_set(STATE, nil)
        state[:tracking] = false if state
        state
      rescue StandardError
        nil
      end

      def stop_tracking
        state = example_state
        state[:tracking] = false if state
      end

      def note_read(name)
        state = example_state
        return unless state && state[:tracking]
        reads = state[:reads]
        return unless reads.size < READ_LIMIT
        path = name.respond_to?(:to_path) ? name.to_path : name
        return unless path.is_a?(String)
        path = project_path(File.expand_path(path))
        reads << path if path && !reads.include?(path)
      rescue StandardError
        nil
      end

      def note_values(source, expected, actual)
        state = example_state
        state[:diff] = [source, expected, actual] if state
      end

      def note_message(source, message)
        state = example_state
        return unless state
        diff = state[:diff]
        state[:diff] = nil
        return unless diff && diff[0].equal?(source) && message.is_a?(String)
        capture(state, message, diff[1], diff[2])
      end

      def note_minitest_diff(expected, actual, output)
        state = example_state
        return unless state && output.is_a?(String)
        capture(state, output, expected, actual)
      end

      # Keeps a failure message with the values compared, for the failure that ends with that message.
      def capture(state, message, expected, actual)
        captures = state[:captures]
        captures << [message, expected, actual] if captures.size < CAPTURE_LIMIT
      end

      # --- run events -----------------------------------------------------------------------------------------

      # Only the first framework to run reports: a process running RSpec can also load Minitest (rspec-rails loads
      # ActiveSupport::TestCase), and Minitest's autorun would then report an empty second run.
      def reporting?(framework)
        @framework.nil? || @framework == framework
      end

      def run_started(framework)
        return unless reporting?(framework)
        @framework = framework
        @examples = 0
        @failures = 0
        @started = Process.clock_gettime(Process::CLOCK_MONOTONIC)
        emit({ "event" => "start", "framework" => framework, "pid" => Process.pid })
        # Test code that starts another test run (a CLI under test, say) must not report into this run's file.
        ENV.delete("LENZ_TEST_REPORT")
      rescue StandardError
        nil
      end

      def run_finished(framework)
        return unless @framework == framework
        duration = @started ? Process.clock_gettime(Process::CLOCK_MONOTONIC) - @started : 0.0
        emit({ "event" => "finish", "examples" => @examples, "failures" => @failures, "duration" => duration })
      rescue StandardError
        nil
      end

      def example(file:, line:, name:, status:, duration:, message:, error:, values:)
        @examples += 1
        @failures += 1 if status == "failed" || status == "error"
        values ||= {}
        expected, expected_cut = values["expected"] ? bounded(values["expected"], VALUE_LIMIT) : [nil, false]
        actual, actual_cut = values["actual"] ? bounded(values["actual"], VALUE_LIMIT) : [nil, false]
        emit({
          "event" => "example",
          "file" => File.expand_path(file.to_s, ROOT),
          "line" => line.is_a?(Integer) && line.positive? ? line : 0,
          "name" => name.to_s,
          "status" => status,
          "duration" => duration.is_a?(Numeric) && duration.finite? ? duration.to_f : 0.0,
          "message" => message ? bounded(message.to_s.gsub(ANSI_RE, ""), MESSAGE_LIMIT)[0] : nil,
          "kind" => values["kind"],
          "expected" => expected,
          "actual" => actual,
          "truncated" => expected_cut || actual_cut,
          "backtrace" => error ? frames(error) : [],
          "fixture" => values["fixture"],
        })
      rescue StandardError, ScriptError
        nil
      end

      # --- failure values -------------------------------------------------------------------------------------

      # The kind and the two strings Lenz compares, or nil when the values are equal or cannot be shown.
      def describe(expected, actual, reads)
        return nil if (expected == actual rescue false)
        found = json_pair(expected, actual)
        if found
          pretty_expected, pretty_actual, value = found
          return { "kind" => "json", "expected" => pretty_expected, "actual" => pretty_actual, "fixture" => fixture(value, reads) }
        end
        return { "kind" => "text", "expected" => expected, "actual" => actual } if expected.is_a?(String) && actual.is_a?(String)
        { "kind" => "text", "expected" => show(expected), "actual" => show(actual) }
      rescue StandardError, ScriptError, SystemStackError
        nil
      end

      def json_pair(expected, actual)
        if Json.document?(expected) && Json.document?(actual)
          parsed_expected = expected
          parsed_actual = actual
        elsif expected.is_a?(String) && actual.is_a?(String)
          parsed_expected = Json.parse(expected)
          parsed_actual = parsed_expected && Json.parse(actual)
        end
        return nil unless parsed_expected && parsed_actual
        pretty_expected = Json.pretty(parsed_expected)
        pretty_actual = Json.pretty(parsed_actual)
        # Distinct values that print alike (symbol and string keys, say) are clearer as Ruby.
        return nil if pretty_expected.nil? || pretty_actual.nil? || pretty_expected == pretty_actual
        [pretty_expected, pretty_actual, parsed_expected]
      end

      # `pretty_inspect` only when the run already loaded `pp`: loading a library here could change the code under test.
      def show(value)
        value.respond_to?(:pretty_inspect) ? value.pretty_inspect.chomp : value.inspect
      rescue StandardError, ScriptError
        begin
          value.inspect
        rescue StandardError, ScriptError
          "#<uninspectable>"
        end
      end

      # The one project file read during the example whose JSON equals the expected value.
      def fixture(expected, reads)
        return nil unless reads && !reads.empty?
        symbols = expected.is_a?(Hash) && expected.each_key.any? { |k| k.is_a?(Symbol) }
        found = reads.select do |path|
          next false unless File.file?(path) && File.size(path) <= VALUE_LIMIT
          text = File.binread(path)
          Json.parse(text) == expected || (symbols && Json.parse(text, symbolize: true) == expected)
        rescue StandardError, ScriptError
          false
        end
        found.size == 1 ? found[0] : nil
      end

      # --- Minitest -------------------------------------------------------------------------------------------

      def minitest_attach
        reporter = ::Minitest.reporter
        reporter << minitest_reporter.new if reporter.respond_to?(:<<)
      rescue StandardError, ScriptError
        nil
      end

      def minitest_reporter
        @minitest_reporter ||= const_set(:MinitestReporter, Class.new(::Minitest::AbstractReporter) do
          def start
            LenzTestReporter.run_started("minitest")
          end

          def record(result)
            LenzTestReporter.minitest_record(result)
          end

          def report
            LenzTestReporter.run_finished("minitest")
          end
        end)
      end

      # Runs in the process that ran the test (a parallel worker too): the values exist only there. The
      # description travels with the failure, as plain strings, to the process that reports it.
      def minitest_finish(test)
        state = example_end
        return unless state
        captures = state[:captures]
        return if captures.empty?
        test.failures.each do |failure|
          next if failure.is_a?(::Minitest::Skip) || failure.is_a?(::Minitest::UnexpectedError)
          message = failure.message
          found = captures.find { |output, _, _| message.end_with?(output) }
          next unless found
          values = describe(found[1], found[2], state[:reads])
          failure.instance_variable_set(:@__lenz_test_report, values) if values
          break
        end
      rescue StandardError, ScriptError
        nil
      end

      def minitest_record(result)
        return unless @framework == "minitest"
        failures = result.failures
        errored = failures.find { |f| f.is_a?(::Minitest::UnexpectedError) }
        failure = errored || failures.first
        status =
          if errored then "error"
          elsif failure.nil? then "passed"
          elsif failure.is_a?(::Minitest::Skip) then "skipped"
          else "failed"
          end
        error = errored ? (errored.respond_to?(:error) ? errored.error : errored.exception) : nil
        message =
          if error then "#{error.class}: #{error.message}"
          elsif failure then failure.message
          end
        values = failure && !errored && failure.instance_variable_get(:@__lenz_test_report)
        file, line = result.respond_to?(:source_location) ? result.source_location : nil
        example(
          file: file || "unknown", line: line, name: "#{result.klass}##{result.name}", status: status,
          duration: result.time, message: message, error: status == "skipped" ? nil : (error || failure),
          values: values.is_a?(Hash) ? values : nil
        )
      rescue StandardError, ScriptError
        nil
      end

      # --- RSpec ----------------------------------------------------------------------------------------------

      def rspec_attach(reporter)
        hook("RSpec::Matchers::MultiMatcherDiff", ::RSpec::Matchers::MultiMatcherDiff) if defined?(::RSpec::Matchers::MultiMatcherDiff)
        reporter.register_listener(RSpecListener.new, *RSpecListener::EVENTS)
        run_started("rspec")
      rescue StandardError, ScriptError
        nil
      end

      def rspec_record(example, status)
        state = example_end
        return unless @framework == "rspec"
        exception = example.exception
        values = nil
        if status == "failed" && state && !state[:captures].empty?
          failures = exception.respond_to?(:failures) && exception.failures.is_a?(Array) ? exception.failures : [exception]
          failures.each do |failure|
            message = failure.message
            found = state[:captures].find { |captured, _, _| captured == message }
            next unless found
            values = describe(found[1], found[2], state[:reads])
            break
          end
        end
        metadata = example.metadata
        result = example.execution_result
        message =
          if status == "failed" && exception
            if defined?(::RSpec::Expectations::ExpectationNotMetError) && exception.is_a?(::RSpec::Expectations::ExpectationNotMetError)
              exception.message
            else
              "#{exception.class}: #{exception.message}"
            end
          elsif status != "passed"
            result.pending_message
          end
        example(
          file: metadata[:absolute_file_path] || metadata[:file_path], line: metadata[:line_number],
          name: example.full_description, status: status, duration: result.run_time, message: message,
          error: status == "failed" ? exception : nil, values: values
        )
      rescue StandardError, ScriptError
        nil
      end

      # --- output ---------------------------------------------------------------------------------------------

      # From the printed backtrace rather than its locations, which still name this file after `clean`.
      def frames(error)
        out = []
        Array(error.backtrace).each do |text|
          match = FRAME_RE.match(text.to_s)
          frame(out, match[1], match[2].to_i, match[3]) if match
          break if out.size >= FRAME_LIMIT
        end
        out
      rescue StandardError
        out || []
      end

      def frame(out, path, line, label)
        return unless path.is_a?(String) && !path.start_with?("(", "<")
        file = project_path(File.expand_path(path, ROOT))
        out << { "file" => file, "line" => line.to_i.positive? ? line.to_i : 0, "label" => label.to_s } if file
      end

      def project_path(path)
        return nil unless path.start_with?(ROOT_SLASH) && !path.start_with?(SELF_PREFIX.chomp(":"))
        inside = path[ROOT_SLASH.size..]
        return nil if inside.start_with?("vendor/", "gems/", ".bundle/") || inside.include?("/gems/")
        path
      end

      def emit(fields)
        line = encode(fields, +"") << "\n"
        @lock.synchronize do
          if @io.nil? || @io_pid != Process.pid
            @io = File.new(REPORT, File::WRONLY | File::APPEND | File::CREAT, 0o600)
            @io.binmode
            @io.sync = true
            @io_pid = Process.pid
          end
          @io.write(line)
        end
      rescue StandardError
        nil
      end

      def encode(value, out)
        case value
        when Raw then out << value.json
        when String then out << bounded(value, MESSAGE_LIMIT)[0].json
        when Integer then out << value.to_s
        when Float then out << (value.finite? ? value.to_s : "null")
        when true then out << "true"
        when false then out << "false"
        when nil then out << "null"
        when Array
          out << "["
          value.each_with_index do |item, i|
            out << "," if i.positive?
            encode(item, out)
          end
          out << "]"
        when Hash
          out << "{"
          value.each_with_index do |(key, item), i|
            out << "," if i.positive?
            out << bounded(key.to_s, MESSAGE_LIMIT)[0].json << ":"
            encode(item, out)
          end
          out << "}"
        else encode(value.to_s, out)
        end
        out
      end

      # The value as a JSON string of at most `limit` escaped bytes, and whether it was shortened.
      def bounded(value, limit)
        text = utf8(value)
        truncated = false
        if text.bytesize > limit
          text = cut(text, limit)
          truncated = true
        end
        loop do
          escaped = text.gsub(ESCAPE_RE, ESCAPES)
          return [Raw.new("\"#{escaped}\""), truncated] if escaped.bytesize <= limit
          text = cut(text, [(text.bytesize * limit / escaped.bytesize) - 64, 0].max)
          truncated = true
        end
      end

      def cut(text, bytes)
        text.byteslice(0, bytes).scrub("")
      end

      def utf8(value)
        text = value.to_s
        return text if text.encoding == Encoding::UTF_8 && text.valid_encoding?
        if [Encoding::UTF_8, Encoding::BINARY, Encoding::US_ASCII].include?(text.encoding)
          text.dup.force_encoding(Encoding::UTF_8).scrub("\uFFFD")
        else
          text.encode(Encoding::UTF_8, invalid: :replace, undef: :replace, replace: "\uFFFD")
        end
      rescue StandardError
        String.new(value.to_s, encoding: Encoding::UTF_8).scrub("\uFFFD")
      end
    end

    # JSON read and pretty-printed here: loading the json library into the run could change the code under test
    # (`defined?(JSON)`, `Object#to_json`). Prints as `JSON.pretty_generate` does: two-space indentation, key order,
    # other objects as their `to_s`; empty containers as `{}` and `[]`, as json 2.10 and later print them.
    module Json
      UNESCAPE = /\\(?:u([dD][89abAB]\h{2})\\u([dD][c-fC-F]\h{2})|u(\h{4})|(.))/m.freeze
      SIMPLE = { '"' => '"', "\\" => "\\", "/" => "/", "b" => "\b", "f" => "\f", "n" => "\n", "r" => "\r", "t" => "\t" }.freeze
      LITERALS = { "true" => true, "false" => false, "null" => nil }.freeze
      DEPTH = 512

      class << self
        def document?(value)
          value.is_a?(Hash) || value.is_a?(Array)
        end

        # The object or array the text holds, or nil.
        def parse(text, symbolize: false)
          return nil if text.bytesize > VALUE_LIMIT
          catch(:invalid) { Parser.new(LenzTestReporter.utf8(text), symbolize).document }
        rescue StandardError
          nil
        end

        # The value as pretty JSON, or nil when it has no JSON form (a non-finite float, a cycle).
        def pretty(value)
          write(value, +"", "", 0)
        rescue StandardError, SystemStackError
          nil
        end

        def write(value, out, indent, depth)
          raise ArgumentError, "nested too deeply" if depth > DEPTH
          case value
          when Hash, Array
            hash = value.is_a?(Hash)
            return out << (hash ? "{}" : "[]") if value.empty?
            inner = "#{indent}  "
            out << (hash ? "{\n" : "[\n")
            value.each_with_index do |entry, i|
              out << ",\n" if i.positive?
              out << inner
              if hash
                out << quote(entry[0].to_s) << ": "
                write(entry[1], out, inner, depth + 1)
              else
                write(entry, out, inner, depth + 1)
              end
            end
            out << "\n" << indent << (hash ? "}" : "]")
          when String then out << quote(value)
          when Integer then out << value.to_s
          when Float
            raise FloatDomainError, value.to_s unless value.finite?
            out << value.to_s
          when true then out << "true"
          when false then out << "false"
          when nil then out << "null"
          else out << quote(value.to_s)
          end
        end

        def quote(text)
          "\"#{LenzTestReporter.utf8(text).gsub(ESCAPE_RE, ESCAPES)}\""
        end
      end

      # One pass of `String#scan` (a regex match at a remembered offset costs a scan of the string) feeding a
      # small state machine; every character outside whitespace starts a token, unexpected ones the last.
      class Parser
        TOKENS = /[ \t\r\n]*+(?:([{}\[\]:,])|"((?:[^"\\\x00-\x1f]++|\\(?:["\\\/bfnrt]|u\h{4}))*+)"|(-?(?:0|[1-9]\d*+)(?:\.\d++)?(?:[eE][+-]?\d++)?)|(true|false|null)|(.))/m.freeze

        def initialize(text, symbolize)
          @text = text
          @symbolize = symbolize
          @stack = []
          @keys = []
          @state = :value
          @root = nil
        end

        def document
          @text.scan(TOKENS) { token(Regexp.last_match) }
          @state == :done && Json.document?(@root) ? @root : nil
        end

        private

        def token(match)
          if (punctuation = match[1])
            punctuate(punctuation)
          elsif (content = match[2])
            if @state == :key || @state == :key_or_close
              key = string(content)
              @keys[-1] = @symbolize ? key.to_sym : key
              @state = :colon
            else
              add(string(content))
            end
          elsif (number = match[3])
            add(number.match?(/[.eE]/) ? Float(number) : Integer(number, 10))
          elsif (literal = match[4])
            add(LITERALS.fetch(literal))
          else
            throw :invalid
          end
        end

        def punctuate(punctuation)
          case punctuation
          when "{", "["
            container = punctuation == "{" ? {} : []
            add(container)
            throw :invalid if @stack.size >= DEPTH
            @stack << container
            @keys << nil
            @state = punctuation == "{" ? :key_or_close : :value_or_close
          when "}", "]"
            top = @stack.last
            hash = punctuation == "}"
            throw :invalid unless top && top.is_a?(Hash) == hash
            throw :invalid unless @state == :comma_or_close || @state == (hash ? :key_or_close : :value_or_close)
            @stack.pop
            @keys.pop
            @state = @stack.empty? ? :done : :comma_or_close
          when ","
            throw :invalid unless @state == :comma_or_close
            @state = @stack.last.is_a?(Hash) ? :key : :value
          when ":"
            throw :invalid unless @state == :colon
            @state = :value
          end
        end

        def add(value)
          throw :invalid unless @state == :value || @state == :value_or_close
          top = @stack.last
          if top.nil?
            @root = value
            @state = :done
          else
            if top.is_a?(Hash)
              top[@keys[-1]] = value
            else
              top << value
            end
            @state = :comma_or_close
          end
        end

        def string(content)
          return content unless content.include?("\\")
          content.gsub(UNESCAPE) do
            if Regexp.last_match(1)
              high = Regexp.last_match(1).hex - 0xD800
              (0x10000 + (high << 10) + Regexp.last_match(2).hex - 0xDC00).chr(Encoding::UTF_8)
            elsif Regexp.last_match(3)
              code = Regexp.last_match(3).hex
              (0xD800..0xDFFF).cover?(code) ? "�" : code.chr(Encoding::UTF_8)
            else
              SIMPLE.fetch(Regexp.last_match(4))
            end
          end
        end
      end
    end

    # --- prepended wrappers: thin, and cleaned from any backtrace that passes through them --------------------

    # File reads during an example, for the fixture that holds the expected value.
    module FileReads
      def read(*args, **options)
        result = super
        LenzTestReporter.note_read(args[0])
        result
      rescue Exception => e # rubocop:disable Lint/RescueException -- only cleans and re-raises
        LenzTestReporter.clean(e)
        raise
      end

      def binread(*args, **options)
        result = super
        LenzTestReporter.note_read(args[0])
        result
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end

      def open(*args, **options)
        LenzTestReporter.note_read(args[0]) unless equal?(::IO) || !reading?(args[1], options)
        super
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end

      private

      def reading?(mode, options)
        mode = options[:mode] if mode.nil? && options.key?(:mode)
        case mode
        when nil then true
        when String then mode.start_with?("r") && !mode.include?("+")
        when Integer then (mode & (::File::WRONLY | ::File::RDWR)).zero?
        else false
        end
      end
    end

    module MinitestRun
      def init_plugins(*)
        result = super
        LenzTestReporter.minitest_attach
        result
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end
    end

    module MinitestLifecycle
      def before_setup
        LenzTestReporter.example_begin
        super
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end

      def after_teardown
        LenzTestReporter.stop_tracking
        super
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      ensure
        LenzTestReporter.minitest_finish(self)
      end
    end

    # `assert_equal` builds its failure message with `diff` before it raises.
    module MinitestDiff
      def diff(exp, act)
        output = super
        LenzTestReporter.note_minitest_diff(exp, act, output)
        output
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end

      # The values again from the failed assertion itself, whose whole message pairs them with the failure: a
      # project helper that replaces `diff` on its test class (to open an external diff tool, say) never reaches
      # the hook above.
      def assert_equal(exp, act, msg = nil)
        super
      rescue ::Minitest::Assertion => e
        LenzTestReporter.note_minitest_diff(exp, act, e.message)
        LenzTestReporter.clean(e)
        raise
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end
    end

    # `RSpec::Expectations.fail_with` builds its message from these before it raises.
    module RSpecDiffFrom
      def from(expected, actual)
        diff = super
        LenzTestReporter.note_values(diff, expected, actual) unless diff.equal?(expected)
        diff
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end
    end

    module RSpecDiffMessage
      def message_with_diff(*)
        message = super
        LenzTestReporter.note_message(self, message)
        message
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end
    end

    module RSpecReporter
      def start(*)
        LenzTestReporter.rspec_attach(self)
        super
      rescue Exception => e # rubocop:disable Lint/RescueException
        LenzTestReporter.clean(e)
        raise
      end
    end

    # A reporter listener, not a formatter: RSpec still chooses and prints its formatters exactly as without it.
    class RSpecListener
      EVENTS = %i[example_started example_finished example_passed example_failed example_pending close].freeze

      def example_started(_notification)
        LenzTestReporter.example_begin
      end

      def example_finished(_notification)
        LenzTestReporter.stop_tracking
      end

      def example_passed(notification)
        LenzTestReporter.rspec_record(notification.example, "passed")
      end

      def example_failed(notification)
        LenzTestReporter.rspec_record(notification.example, "failed")
      end

      def example_pending(notification)
        example = notification.example
        LenzTestReporter.rspec_record(example, example.metadata[:skip] ? "skipped" : "pending")
      end

      def close(_notification)
        LenzTestReporter.run_finished("rspec")
      end
    end
  end

  LenzTestReporter.activate
end
