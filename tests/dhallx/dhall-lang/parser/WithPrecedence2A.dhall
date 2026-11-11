-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithPrecedence2A.dhall | FileCheck %s

-- CHECK: {{[{] x = 0 [}] with x = 1 \+ 1}}
