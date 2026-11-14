-- RUN: %dhall --parse %lang/tests/parser/success/text/twoLinesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"foo}}
-- CHECK-NEXT: {{bar"}}
