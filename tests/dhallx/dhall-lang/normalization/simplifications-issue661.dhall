-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/issue661A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\old : [{] a : Natural [}] -> [{] z = \[[{] b = "Hello", c = \[old\.a\] [}], [{] b = "Bye", c = \[old\.a\] [}]\] [}]}}
