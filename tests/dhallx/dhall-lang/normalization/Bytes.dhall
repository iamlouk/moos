-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/BytesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bytes}}
