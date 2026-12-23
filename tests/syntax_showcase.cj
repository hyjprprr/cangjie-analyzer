// ============================================================
// 仓颉语法高亮 / 语义分析展示文件
// 覆盖：注释类型、基础数据类型、文本（字符串）类型、结构体等
// ============================================================

package demo.showcase

import std.collection.{ArrayList, HashMap}
import std.io.*

// ------------------------------------------------------------
// 一、注释类型
// ------------------------------------------------------------

// 单行注释：// 之后到行尾的内容，支持中文、符号与代码片段 let x = 42
/// 文档风格行注释：以三个斜杠开头，常用于说明类型或函数用途
/* 单行块注释：星号加斜杠之前的内容均为注释 */
/*
 * 多行块注释：
 * 支持 * 号边框、中文与代码字样 func foo(): Unit
 * 行内双斜杠与块注释起始符在块注释中不会开启新注释
 */
// 行尾注释示例：前面的代码不会受注释影响

// ------------------------------------------------------------
// 二、基础数据类型与字面量
// ------------------------------------------------------------

func demoPrimitiveTypes(): Unit {
    // 布尔与数值类型
    let flag: Bool = true
    let off: Bool = false

    let i8v: Int8 = -128
    let i16v: Int16 = 32_768
    let i32v: Int32 = 0x7FFF_FFFF
    let i64v: Int64 = 9_007_199_254_740_991
    let inative: IntNative = 100

    let u8v: Uint8 = 255
    let u16v: Uint16 = 0xFFFF
    let u32v: Uint32 = 4_294_967_295
    let u64v: Uint64 = 0xFFFF_FFFF_FFFF_FFFF
    let unative: UintNative = 200

    let f16v: Float16 = 1.5
    let f32v: Float32 = 3.14f32
    let f64v: Float64 = 6.02214076e23

    // 字符、字节与 Unit
    let ch: Rune = r'中'
    let ascii: Rune = r'A'
    let byteVal = b'Z'
    let unitVal: Unit = ()

    // 整数字面量进制与后缀
    let dec = 1_234_567i64
    let hex = 0xDEAD_BEEFu32
    let bin = 0b1010_0101u8
    let oct = 0o755i32
    let sci = 1.25e-3f64

    println("${flag} ${i8v} ${i64v} ${f64v} ${ch} ${ascii} ${byteVal} ${unitVal}")
}

// ------------------------------------------------------------
// 三、文本类型：普通字符串、转义、插值、多行与原始字符串
// ------------------------------------------------------------

func demoTextTypes(name: String): Unit {
    // 普通字符串：字符串中的 // 与 /* 不是注释
    let plain = "Hello, Cangjie! // 这不是注释 /* 也不是 */"
    let escaped = "制表\t换行\n反斜杠\\双引号\"美元\$ unicode \u{4E2D}\u{6587}"
    let interpolated = "你好，${name}！1 + 2 = ${1 + 2}"
    let dollarOnly = "$ 与 {} 都是普通字符"
    let nestedQuote = "外层 ${"内层字符串"} 结束"

    // 多行字符串（三引号），支持插值与转义
    let multiLine = """
        第一行：// 这行不是注释
        第二行：${name}，制表\t缩进
        第三行：支持 \u{4E2D} 文
        """

    // 多行原始字符串（# 号数量决定结束边界，不处理转义与插值）
    let raw1 = #"原始字符串：${name} \n 不会转义"#
    let raw2 = ##"可包含 " 与 #\" 组合的 ##"##
    let raw3 = ###"可包含 ##" 和 #" 的原始文本"###
    let raw4 = ####"四层 # 边界，支持多行
第二行内容：// 不是注释"####
    // 单引号 raw string（语义层会覆盖编辑器误判的字符常量着色）
    let rawSingle = #'单引号原始字符串，${name} 不插值'#
    let rawSingle2 = ##'单引号双 # 边界'##

    // 字节串与 j 字符串
    let runeVal: Rune = r'文'
    let byteStr = b"ABC\u{41}"
    let jStr = j"JSON-like \u{0041}"

    println(plain)
    println(escaped)
    println(interpolated)
    println(multiLine)
    println("${raw1} ${raw2} ${raw3} ${raw4} ${rawSingle} ${rawSingle2}")
    println("${runeVal} ${byteStr} ${jStr}")
}

// ------------------------------------------------------------
// 四、复合 / 引用类型
// ------------------------------------------------------------

func demoCompositeTypes(): Unit {
    let numbers: Array<Int64> = [1, 2, 3, 4, 5]
    let matrix: Array<Array<Int64>> = [[1, 2], [3, 4]]
    let list: ArrayList<String> = ArrayList<String>()
    let dict: HashMap<String, Int64> = HashMap<String, Int64>()
    let pair: (Int64, String) = (42, "答案")
    let nullable: Option<String> = None

    list.add("仓颉")
    dict.add("key", 100)
    println("${numbers[0]} ${matrix[1][0]} ${pair} ${nullable}")
}

// ------------------------------------------------------------
// 五、结构体（字段、构造器、方法、运算符重载、属性）
// ------------------------------------------------------------

struct Point2D {
    public var x: Float64
    public var y: Float64
    private let label: String = "point"
    static let originName: String = "origin"

    public init(x: Float64, y: Float64) {
        this.x = x
        this.y = y
    }

    static init() {
        // 静态初始化块
    }

    public func distanceTo(other: Point2D): Float64 {
        let dx = this.x - other.x
        let dy = this.y - other.y
        return (dx * dx + dy * dy) ** 0.5
    }

    public func describe(): String {
        return "${label}(${x}, ${y})"
    }

    public prop labelText: String {
        get() {
            return this.label
        }
    }

    public operator func +(other: Point2D): Point2D {
        return Point2D(this.x + other.x, this.y + other.y)
    }
}

// 使用 const / public 字段的结构体
struct Color {
    public let r: Uint8
    public let g: Uint8
    public let b: Uint8

    public init(r: Uint8, g: Uint8, b: Uint8) {
        this.r = r
        this.g = g
        this.b = b
    }

    public func toHex(): String {
        return "r=${r}, g=${g}, b=${b}"
    }
}

// 泛型结构体
struct Box<T> {
    private var value: T

    public init(value: T) {
        this.value = value
    }

    public func get(): T {
        return this.value
    }

    public func set(newValue: T): Unit {
        this.value = newValue
    }
}

// ------------------------------------------------------------
// 六、接口、类、枚举、类型别名与注解
// ------------------------------------------------------------

interface Shape {
    func area(): Float64
    func name(): String
}

open class BaseShape {
    protected var kind: String = "base"

    public init() {}

    public func describe(): String {
        return "kind=${kind}"
    }
}

public class Circle <: BaseShape & Shape {
    private let radius: Float64

    public init(radius: Float64) {
        this.radius = radius
        this.kind = "circle"
    }

    public override func describe(): String {
        return "Circle(r=${radius})"
    }

    public func area(): Float64 {
        return 3.14159 * radius * radius
    }

    public func name(): String {
        return "circle"
    }
}

enum Direction {
    | Up | Down | Left | Right
}

enum ParseResult<T> {
    | Ok(T)
    | Err(String)
}

type Meter = Float64
type StringList = ArrayList<String>

@Entry
func demoAnnotations(): Unit {
    println("annotation demo")
}

// ------------------------------------------------------------
// 七、控制流与函数（折叠、跳转、语义 token 展示）
// ------------------------------------------------------------

func demoControlFlow(values: Array<Int64>): Int64 {
    var total = 0

    if (values.size > 0) {
        for (v in values) {
            if (v % 2 == 0) {
                total += v
            } else {
                total -= v
            }
        }
    } else {
        return 0
    }

    var i = 0
    while (i < 3) {
        i += 1
    }

    let matched = match (i) {
        case 1 => "one"
        case 2 => "two"
        case _ => "other"
    }

    let doubled = values.map { x => x * 2 }

    try {
        println("${matched} ${doubled}")
    } catch (e: Exception) {
        println("error: ${e}")
    } finally {
        println("done")
    }

    return total
}

func demoThrow(): Nothing {
    throw Exception("unreachable")
}

main(): Int64 {
    demoPrimitiveTypes()
    demoTextTypes("仓颉")
    demoCompositeTypes()

    let p1 = Point2D(1.0, 2.0)
    let p2 = Point2D(3.0, 4.0)
    let p3 = p1 + p2
    let c = Color(255, 128, 0)
    let box = Box<String>("泛型")
    let circle = Circle(2.5)

    println(p3.describe())
    println("${p1.distanceTo(p2)} ${c.toHex()} ${box.get()} ${circle.area()}")
    println(demoControlFlow([1, 2, 3, 4, 5]))
    return 0
}
