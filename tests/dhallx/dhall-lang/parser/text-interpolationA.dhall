-- RUN: %dhall --parse %lang/tests/parser/success/text/interpolationA.dhall | FileCheck %s

-- CHECK: {{"\$[{]Natural/show 1[}]      foo}}
-- CHECK-NEXT: {{  bar}}
-- CHECK-NEXT: {{"}}
