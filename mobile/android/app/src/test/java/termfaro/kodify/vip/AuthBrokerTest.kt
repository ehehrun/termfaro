package termfaro.kodify.vip

import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import org.junit.Assert.*
import org.junit.Test

class AuthBrokerTest {
    @Test
    fun repeatedKeyboardInteractiveRoundsDoNotReuseAnswers() = runBlocking {
        val broker = AuthBroker()
        val thread = Executors.newSingleThreadExecutor()
        try {
            val worker =
                thread.submit<List<AuthResponse>> {
                    listOf(
                        broker.ask(
                            AuthRequest(
                                "Authentication",
                                "Round1",
                                listOf(
                                    AuthField("Password:", false),
                                    AuthField("Verification code:", false),
                                ),
                            )
                        ),
                        broker.ask(
                            AuthRequest(
                                "Authentication",
                                "Round2",
                                listOf(AuthField("Verification code:", false)),
                            )
                        ),
                    )
                }
            val first = withTimeout(5000) { broker.pending.filterNotNull().first() }
            broker.answer(first.id, AuthResponse(true, listOf("password", "123456")))
            val second =
                withTimeout(5000) { broker.pending.filterNotNull().first { it.id != first.id } }
            assertEquals(1, second.fields.size)
            broker.answer(first.id, AuthResponse(true, listOf("old-answer")))
            assertFalse(worker.isDone)
            broker.answer(second.id, AuthResponse(true, listOf("654321")))
            val answers = worker.get(5, TimeUnit.SECONDS)
            assertEquals(listOf("password", "123456"), answers[0].values)
            assertEquals(listOf("654321"), answers[1].values)
        } finally {
            broker.cancel()
            thread.shutdownNow()
        }
    }

    @Test
    fun cancellationReleasesCurrentAndSubsequentPrompts() = runBlocking {
        val broker = AuthBroker()
        val thread = Executors.newSingleThreadExecutor()
        try {
            val worker =
                thread.submit<AuthResponse> {
                    broker.ask(AuthRequest("OTP", "", listOf(AuthField("OTP", false))))
                }
            withTimeout(5000) { broker.pending.filterNotNull().first() }
            broker.cancel()
            assertFalse(worker.get(5, TimeUnit.SECONDS).accepted)
            assertFalse(broker.ask(AuthRequest("OTP", "", emptyList())).accepted)
        } finally {
            thread.shutdownNow()
        }
    }
}
