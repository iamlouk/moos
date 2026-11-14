-- RUN: %dhall --parse %lang/tests/parser/success/text/interpolatedDoubleQuotedStringA.dhall | FileCheck %s

-- CHECK: {{"ABC\$[{]Natural/show 123[}]"}}
