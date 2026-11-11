-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionByTypeEmptyA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
