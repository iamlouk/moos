-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/multiLineA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{" foo}}
-- CHECK-NEXT: {{bar}}
-- CHECK-NEXT: {{"}}
