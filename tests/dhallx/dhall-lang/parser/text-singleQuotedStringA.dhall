-- RUN: %dhall --parse %lang/tests/parser/success/text/singleQuotedStringA.dhall | FileCheck %s

-- CHECK: {{"ABC}}
-- CHECK-NEXT: {{DEF}}
-- CHECK-NEXT: {{"}}
