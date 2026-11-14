-- RUN: %dhall --parse %lang/tests/parser/success/text/interpolatedSingleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"ABC}}
-- CHECK-NEXT: {{\$[{]Natural/show 123[}]}}
-- CHECK-NEXT: {{"}}
