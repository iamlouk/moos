-- RUN: %dhall --parse %lang/tests/parser/success/text/twoLinesA.dhall | FileCheck %s

-- CHECK: {{"foo}}
-- CHECK-NEXT: {{bar"}}
