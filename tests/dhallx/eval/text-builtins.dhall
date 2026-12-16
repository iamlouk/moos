-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: chars = ["a", "é", "🎉"]
-- CHECK: len = 3
-- CHECK: lines = ["a", "b"]
-- CHECK: linesCr = ""a\r|b""
-- CHECK: pad = "   hi"
-- CHECK: padLong = "hello"
-- CHECK: rep = "hahaha"
-- CHECK: spaces = "   "
-- CHECK: split = ["a", "", "b", ""]
-- CHECK: splitEmptySep = ["a", "b"]
-- CHECK: splitEmptyText = [""]
-- CHECK: stuck = \x : Text -> Text/trim x
-- CHECK: toInt = Some -42
-- CHECK: toIntBad = None Integer
-- CHECK: toIntPlus = Some +42
-- CHECK: toNat = Some 42
-- CHECK: toNatBad = None Natural
-- CHECK: toNatPlus = None Natural
-- CHECK: trim = "hi"
-- CHECK: trimWs = ""x""
-- CHECK: words = ["a", "b", "c"]

{
  split = Text/split "," "a,,b,",
  splitEmptySep = Text/split "" "ab",
  splitEmptyText = Text/split "," "",
  chars = Text/toCharacters "aé🎉",
  words = Text/words "  a \t b\n c ",
  lines = Text/lines "a\nb\n",
  linesCr = Text/show (Text/concatSep "|" (Text/lines "a\r\nb")),
  trim = Text/trim "  hi  ",
  trimWs = Text/show (Text/trim " \t\n x \r\n"),
  len = Text/length "aé🎉",
  toNat = Text/toNatural "42",
  toNatPlus = Text/toNatural "+42",
  toNatBad = Text/toNatural "4x",
  toInt = Text/toInteger "-42",
  toIntPlus = Text/toInteger "+42",
  toIntBad = Text/toInteger "-",
  rep = Text/replicate 3 "ha",
  spaces = Text/spaces 3,
  pad = Text/pad 5 "hi",
  padLong = Text/pad 1 "hello",
  stuck = \(x : Text) -> Text/trim x,
}
