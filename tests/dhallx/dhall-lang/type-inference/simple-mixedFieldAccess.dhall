-- RUN: %dhall --check %lang/tests/type-inference/success/simple/mixedFieldAccessA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<Private \| Public>}}
