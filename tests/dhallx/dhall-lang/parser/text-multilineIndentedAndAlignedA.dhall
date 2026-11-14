-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineIndentedAndAlignedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"hai}}
-- CHECK-NEXT: {{there}}
-- CHECK-NEXT: {{"}}
