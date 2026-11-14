-- RUN: %dhall --parse %lang/tests/parser/success/text/interiorIndentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"foo}}
-- CHECK-NEXT: {{bar}}
-- CHECK-NEXT: {{"}}
