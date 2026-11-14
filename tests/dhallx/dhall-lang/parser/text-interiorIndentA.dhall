-- RUN: %dhall --parse %lang/tests/parser/success/text/interiorIndentA.dhall | FileCheck %s

-- CHECK: {{"foo}}
-- CHECK-NEXT: {{bar}}
-- CHECK-NEXT: {{"}}
