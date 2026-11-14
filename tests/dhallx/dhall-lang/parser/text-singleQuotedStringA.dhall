-- RUN: %dhall --parse %lang/tests/parser/success/text/singleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"ABC}}
-- CHECK-NEXT: {{DEF}}
-- CHECK-NEXT: {{"}}
