-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitNixLikeA.dhall | FileCheck %s

-- CHECK: {{[{] x\.y = 1, x\.z = True [}]}}
