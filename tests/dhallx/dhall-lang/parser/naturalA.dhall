-- RUN: %dhall --parse %lang/tests/parser/success/naturalA.dhall | FileCheck %s

-- CHECK: {{\[0, 1, 10\]}}
