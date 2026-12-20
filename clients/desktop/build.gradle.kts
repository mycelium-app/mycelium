import org.jetbrains.compose.desktop.application.dsl.TargetFormat

plugins {
    alias(libs.plugins.kotlinJvm)
    alias(libs.plugins.kotlinSerialization)
    alias(libs.plugins.composeCompiler)
    alias(libs.plugins.composeMultiplatform)
}

dependencies {
    implementation(project(":shared"))
    implementation(libs.compose.desktop)
    implementation(libs.kotlinx.coroutines.swing)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.dbus.java.core)
    implementation(libs.dbus.java.unixsocket)
    implementation(libs.sentry.java)

    testImplementation(libs.kotlin.test)
    testImplementation(libs.compose.ui.test)
    testImplementation(libs.ktor.client.mock)
    testImplementation(libs.ktor.client.cio)
    testImplementation(libs.ktor.server.cio)
    testImplementation(libs.ktor.server.websockets)
    testImplementation(libs.kotlinx.coroutines.test)
}

val jcefOpens = listOf(
    "--add-opens=java.desktop/sun.awt=ALL-UNNAMED",
    "--add-opens=java.desktop/java.awt.peer=ALL-UNNAMED",
    "--add-opens=java.desktop/sun.lwawt=ALL-UNNAMED",
    "--add-opens=java.desktop/sun.lwawt.macosx=ALL-UNNAMED",
)

tasks.test {
    useJUnit()
    jvmArgs(jcefOpens)
    maxParallelForks = (Runtime.getRuntime().availableProcessors() / 2).coerceIn(1, 2)
}

compose.desktop {
    application {
        mainClass = "mycelium.desktop.MainKt"
        jvmArgs(*jcefOpens.toTypedArray())

        nativeDistributions {
            targetFormats(TargetFormat.Deb, TargetFormat.Dmg, TargetFormat.Msi)
            packageName = "mycelium"
            packageVersion = System.getenv("MYCELIUM_VERSION")?.removePrefix("v") ?: "1.0.0"
            System.getenv("MYCELIUM_JBR_HOME")?.let { javaHome = it }
            modules("jcef", "jdk.unsupported", "java.desktop")
            macOS {
                bundleID = "app.mycelium.desktop"
                packageVersion = "1.0.0"
            }
        }
    }
}
