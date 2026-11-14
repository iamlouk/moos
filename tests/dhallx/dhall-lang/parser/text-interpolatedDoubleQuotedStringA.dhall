-- RUN: %dhall --parse %lang/tests/parser/success/text/interpolatedDoubleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"ABC\$[{]Natural/show 123[}]"}}
