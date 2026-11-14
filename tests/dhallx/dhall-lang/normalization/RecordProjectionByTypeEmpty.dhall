-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionByTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{]=[}]}}
