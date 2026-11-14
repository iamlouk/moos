-- RUN: %dhall --parse %lang/tests/parser/success/labelA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let _ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-/ = 1 in _ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-/}}
