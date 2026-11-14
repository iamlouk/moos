-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineIndentedAndAlignedA.dhall | FileCheck %s

-- CHECK: {{"hai}}
-- CHECK-NEXT: {{there}}
-- CHECK-NEXT: {{"}}
