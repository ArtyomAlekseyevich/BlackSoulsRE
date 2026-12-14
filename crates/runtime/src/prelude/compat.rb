# Shims so scripts written for Ruby 1.9 run on a current Ruby.

$VERBOSE = nil
$TEST = false
$BTEST = false

Fixnum = Integer unless defined?(Fixnum)
Bignum = Integer unless defined?(Bignum)

class << File
  alias_method :exists?, :exist? unless method_defined?(:exists?)
end

class << Dir
  alias_method :exists?, :exist? unless method_defined?(:exists?)
end

class Object
  def taint; self; end
  def untaint; self; end
  def tainted?; false; end
end

# Windows DLL calls have nowhere to go. Every call answers 0, which callers
# treat as "not available". Each distinct function is logged once.
class Win32API
  @@seen = {}

  def initialize(dll, func, *_signature)
    @dll, @func = dll.to_s, func.to_s
  end

  def call(*_args)
    key = "#{@dll}##{@func}"
    unless @@seen[key]
      @@seen[key] = true
      RGX.log("Win32API stub: #{key}")
    end
    0
  end
  alias_method :Call, :call
end

class RGSSError < StandardError; end
class RGSSReset < Exception; end
