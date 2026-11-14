-- RUN: %dhall --parse %lang/tests/parser/success/naturalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[0, 1, 10\]}}
