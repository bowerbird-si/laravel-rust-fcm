<?php

// The PHP oracle for laravel-rust-fcm.
//
// Runs every case in ../cases through laravel-notification-channels/fcm 6.2.0, and through the kreait/firebase-php
// pipeline its channels send with, then writes ../fixtures/<group>.json. Start it with `scripts/kit parity
// regenerate`.
//
// Nothing here reaches Firebase or Google: the service account is synthetic, every HTTP reply is scripted, and
// the clock google/auth reads is frozen (freeze-time.php), so a run writes the same bytes as the last one.

use Beste\Clock\FrozenClock;
use Google\Auth\Credentials\ServiceAccountCredentials;
use Google\Auth\HttpHandler\HttpHandlerFactory;
use GuzzleHttp\Client;
use GuzzleHttp\Exception\ConnectException;
use GuzzleHttp\Exception\RequestException;
use GuzzleHttp\Handler\MockHandler;
use Kreait\Firebase\Contract\Messaging as MessagingContract;
use Kreait\Firebase\Exception\Messaging\ApiConnectionFailed;
use Kreait\Firebase\Exception\Messaging\AuthenticationError;
use Kreait\Firebase\Exception\Messaging\InvalidArgument;
use Kreait\Firebase\Exception\Messaging\InvalidMessage;
use Kreait\Firebase\Exception\Messaging\MessagingError;
use Kreait\Firebase\Exception\Messaging\NotFound;
use Kreait\Firebase\Exception\Messaging\QuotaExceeded;
use Kreait\Firebase\Exception\Messaging\SenderIdMismatch;
use Kreait\Firebase\Exception\Messaging\ServerError;
use Kreait\Firebase\Exception\Messaging\ServerUnavailable;
use Kreait\Firebase\Exception\MessagingException;
use Kreait\Firebase\Factory;
use Kreait\Firebase\Http\HttpClientOptions;
use Kreait\Firebase\Messaging\AppInstance;
use Kreait\Firebase\Messaging\Message;
use Kreait\Firebase\Messaging\MessageData;
use Kreait\Firebase\Messaging\MessageTarget;
use Kreait\Firebase\Messaging\Messages;
use Kreait\Firebase\Messaging\MulticastSendReport;
use Kreait\Firebase\Messaging\RegistrationToken;
use Kreait\Firebase\Messaging\RegistrationTokens;
use Kreait\Firebase\Messaging\SendReport;
use Kreait\Firebase\Messaging\Topic;
use Kreait\Firebase\Messaging\TopicSubscriptions;
use NotificationChannels\Fcm\FcmChannel;
use NotificationChannels\Fcm\FcmMessage;
use NotificationChannels\Fcm\FcmTopicChannel;
use NotificationChannels\Fcm\Resources\FcmResource;
use NotificationChannels\Fcm\Resources\Notification as FcmNotification;
use Illuminate\Events\Dispatcher;
use Illuminate\Notifications\AnonymousNotifiable;
use Illuminate\Notifications\Events\NotificationFailed;
use Illuminate\Notifications\Notifiable;
use Illuminate\Notifications\Notification;
use Illuminate\Support\Collection;
use Illuminate\Support\Traits\Macroable;
use Psr\Http\Message\RequestInterface;
use Psr\Http\Message\ResponseInterface;

require __DIR__ . '/vendor/autoload.php';
require __DIR__ . '/freeze-time.php';

const FROZEN_NOW = '2026-01-01T00:00:00+00:00';
const TOKEN_URL = 'https://oauth2.googleapis.com/token';
const FCM_SCOPE = 'https://www.googleapis.com/auth/firebase.messaging';
const ACCESS_TOKEN = 'synthetic-access-token';
const SENT = '{"name":"projects/conformance-synthetic-project/messages/1234567890"}';


// ----------------------------------------------------------------------------------------------------------------
// Inputs

/**
 * The synthetic service account every case shares. `cases/service-account.json` names the file its private key
 * is kept in, `cases/synthetic-rsa-key.pem`: GitHub's push protection reads a complete service-account file as
 * a live credential, synthetic or not.
 */
function service_account(): array
{
    $cases = dirname(__DIR__) . '/cases';
    $account = json_decode((string) file_get_contents("{$cases}/service-account.json"), true, 512, JSON_THROW_ON_ERROR);
    $key = $account['private_key_file'];
    unset($account['private_key_file']);

    return ['type' => $account['type']] + ['private_key' => trim((string) file_get_contents("{$cases}/{$key}"))] + $account;
}

function frozen_now(): DateTimeImmutable
{
    return new DateTimeImmutable(FROZEN_NOW);
}

function without_id(array $case): array
{
    unset($case['id']);
    return $case;
}

/**
 * A value from a case, as PHP sees it. Three forms stand for values JSON can not hold, or that get long:
 * `{"$binary_hex": "c328"}` is a string that is not UTF-8, `{"$notification": {...}}` is a `Notification`
 * made from named arguments, and `{"$tokens": 500}` is a list of that many device tokens.
 */
function resolve(mixed $value): mixed
{
    if (!is_array($value)) {
        return $value;
    }
    $keys = array_keys($value);
    if ($keys === ['$binary_hex']) {
        return hex2bin($value['$binary_hex']);
    }
    if ($keys === ['$notification']) {
        return new FcmNotification(...$value['$notification']);
    }
    if ($keys === ['$tokens']) {
        return array_map(fn (int $index) => sprintf('token-%04d', $index), range(1, (int) $value['$tokens']));
    }
    foreach ($value as $key => $item) {
        $value[$key] = resolve($item);
    }
    return $value;
}

/** A message from a case: `create` holds the named constructor arguments, `calls` the fluent calls after it. */
function build_message(array $spec, array $clients = []): FcmMessage
{
    $arguments = [];
    foreach ($spec['create'] ?? [] as $name => $value) {
        $arguments[$name] = resolve($value);
    }
    $message = new FcmMessage(...$arguments);
    foreach ($spec['calls'] ?? [] as $call) {
        $method = array_shift($call);
        $arguments = array_map(resolve(...), $call);
        $message = $message->{$method}(...$arguments);
    }
    if (($spec['client'] ?? null) !== null) {
        $message = $message->usingClient($clients[$spec['client']]);
    }
    return $message;
}

// ----------------------------------------------------------------------------------------------------------------
// Outputs

function encode(mixed $value): string
{
    return json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
}

function write(string $path, array $data): void
{
    file_put_contents($path, json_encode($data, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR) . "\n");
}

/**
 * What PHP threw, where a case does not expect a value. Where PHP names the line of this file the value came
 * from, the message says so in a way that stays the same when the file changes.
 */
function thrown(Throwable $error): array
{
    $message = preg_replace('/, called in .+ on line \d+$/', ', called in the oracle', $error->getMessage());
    $message = str_replace(dirname(__DIR__, 2), '<repo>', $message);

    return ['class' => get_class($error), 'message' => $message];
}

/** A messaging exception as the port sees it. `retry_after_seconds` is counted from the frozen clock. */
function error_summary(Throwable $error): array
{
    $summary = thrown($error);
    if ($error instanceof MessagingException) {
        $summary['errors'] = $error->errors();
        $retryAfter = null;
        if (($error instanceof QuotaExceeded || $error instanceof ServerUnavailable) && $error->retryAfter() !== null) {
            $retryAfter = $error->retryAfter()->getTimestamp() - frozen_now()->getTimestamp();
        }
        $summary['retry_after_seconds'] = $retryAfter;
    }
    return $summary;
}

function item_summary(SendReport $item): array
{
    $error = $item->error();
    return [
        'target' => ['type' => $item->target()->type(), 'value' => $item->target()->value()],
        'success' => $item->isSuccess(),
        'result' => $item->result(),
        'error' => $error === null ? null : error_summary($error),
        'target_was_invalid' => $item->messageTargetWasInvalid(),
        'message_was_invalid' => $item->messageWasInvalid(),
        'sent_to_unknown_token' => $item->messageWasSentToUnknownToken(),
    ];
}

/**
 * A report without its repeats: the counts, every item that failed with its index, and the first that
 * succeeded. A list of tokens that is long is written as its length and its two ends.
 */
function report_summary(MulticastSendReport $report): array
{
    $first = null;
    $failed = [];
    foreach ($report->getItems() as $index => $item) {
        if ($item->isFailure()) {
            $failed[] = ['index' => $index] + item_summary($item);
        } elseif ($first === null) {
            $first = ['index' => $index] + item_summary($item);
        }
    }

    return [
        'count' => $report->count(),
        'successes' => $report->successes()->count(),
        'failures' => $report->failures()->count(),
        'has_failures' => $report->hasFailures(),
        'first_success' => $first,
        'failed' => $failed,
        'valid_tokens' => token_list($report->validTokens()),
        'unknown_tokens' => token_list($report->unknownTokens()),
        'invalid_tokens' => token_list($report->invalidTokens()),
    ];
}

/** A short list as it is; a long one as its length and its first and last element. */
function token_list(array $tokens): array
{
    if (count($tokens) <= 10) {
        return array_values($tokens);
    }

    return ['count' => count($tokens), 'first' => $tokens[0], 'last' => $tokens[count($tokens) - 1]];
}

function event_summary(NotificationFailed $event): array
{
    return [
        'event' => get_class($event),
        'channel' => $event->channel,
        'notifiable' => get_class($event->notifiable),
        'notification' => get_class($event->notification),
        'data' => array_keys($event->data),
        'report' => ($report = $event->data['report'] ?? null) === null ? null : ($report instanceof MulticastSendReport ? report_summary($report) : item_summary($report)),
        'exception' => isset($event->data['exception']) ? error_summary($event->data['exception']) : null,
    ];
}

/**
 * Every HTTP request the pipeline made, as it went out, with the headers the SDK sets. What Guzzle adds for
 * the transport (`host`, `user-agent`, the client library's own name) is left out: it is not the package's.
 */
function describe(RequestInterface $request): array
{
    $headers = [];
    foreach ($request->getHeaders() as $name => $values) {
        $headers[strtolower($name)] = implode(', ', $values);
    }

    return [
        'method' => $request->getMethod(),
        'url' => (string) $request->getUri(),
        'headers' => array_intersect_key($headers, array_flip(['content-type', 'content-length', 'accept', 'authorization', 'cache-control'])),
        'body' => (string) $request->getBody(),
    ];
}

/** The requests that went to FCM, without the one that fetched the access token. */
function fcm_requests(array $requests): array
{
    return array_values(array_filter($requests, fn (array $request) => !str_starts_with($request['url'], TOKEN_URL)));
}

// ----------------------------------------------------------------------------------------------------------------
// The doubles

/** A `Messaging` that records what a channel hands it and answers what the case says. */
final class RecordingMessaging implements MessagingContract
{
    public array $calls = [];

    public function __construct(private readonly array $script) {}

    public function send(Message|array $message, bool $validateOnly = false): array
    {
        $this->calls[] = ['method' => 'send', 'validate_only' => $validateOnly, 'message' => $message->jsonSerialize()];
        return $this->outcome($this->step('send'));
    }

    public function sendMulticast(Message|array $message, RegistrationTokens|RegistrationToken|array|string $registrationTokens, bool $validateOnly = false): MulticastSendReport
    {
        // A chunk keeps its keys, so the list is renumbered before its indexes are read.
        $tokens = array_values((array) $registrationTokens);
        $this->calls[] = ['method' => 'send_multicast', 'validate_only' => $validateOnly, 'tokens' => token_list($tokens), 'message' => $message->jsonSerialize()];

        $step = $this->step('send_multicast');
        if (isset($step['throws'])) {
            throw double_exception($step['throws']);
        }
        // `every` answers each token of the call; `failures` names the indexes that fail.
        $items = [];
        $specs = isset($step['every'])
            ? array_map(fn ($index, $token) => ['target' => $token] + (isset(($step['failures'] ?? [])[$index]) ? ['error' => $step['failures'][$index]] : []), array_keys($tokens), $tokens)
            : $step['items'];
        foreach ($specs as $item) {
            $target = MessageTarget::with($item['type'] ?? 'token', (string) $item['target']);
            $items[] = isset($item['error'])
                ? SendReport::failure($target, double_exception($item['error']))
                : SendReport::success($target, $item['result'] ?? []);
        }

        return MulticastSendReport::withItems($items);
    }

    private function step(string $method): array
    {
        $seen = count(array_filter($this->calls, fn (array $call) => $call['method'] === $method)) - 1;
        if (!isset($this->script[$method][$seen])) {
            throw new LogicException("the case scripts no {$method} reply for call " . ($seen + 1));
        }

        return $this->script[$method][$seen];
    }

    private function outcome(array $step): array
    {
        if (isset($step['throws'])) {
            throw double_exception($step['throws']);
        }

        return $step['returns'] ?? [];
    }

    public function sendAll(array|Messages $messages, bool $validateOnly = false): MulticastSendReport
    {
        throw new LogicException('not scripted');
    }

    public function validate(Message|array $message): array
    {
        throw new LogicException('not scripted');
    }

    public function validateRegistrationTokens(RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function subscribeToTopic(string|Topic $topic, RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function subscribeToTopics(iterable $topics, RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function unsubscribeFromTopic(string|Topic $topic, RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function unsubscribeFromTopics(array $topics, RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function unsubscribeFromAllTopics(RegistrationTokens|RegistrationToken|array|string $registrationTokenOrTokens): array
    {
        throw new LogicException('not scripted');
    }

    public function getAppInstance(RegistrationToken|string $registrationToken): AppInstance
    {
        throw new LogicException('not scripted');
    }
}

/** The exception a double throws: a messaging exception by its short name, or `InvalidArgumentException`. */
function double_exception(array $spec): Throwable
{
    static $classes = [
        'InvalidArgument' => InvalidArgument::class,
        'AuthenticationError' => AuthenticationError::class,
        'SenderIdMismatch' => SenderIdMismatch::class,
        'NotFound' => NotFound::class,
        'QuotaExceeded' => QuotaExceeded::class,
        'ServerError' => ServerError::class,
        'ServerUnavailable' => ServerUnavailable::class,
        'MessagingError' => MessagingError::class,
        'InvalidMessage' => InvalidMessage::class,
        'ApiConnectionFailed' => ApiConnectionFailed::class,
        'FirebaseInvalidArgumentException' => Kreait\Firebase\Exception\InvalidArgumentException::class,
        'InvalidArgumentException' => InvalidArgumentException::class,
    ];
    $class = $classes[$spec['class']];
    $error = new $class($spec['message']);
    if (isset($spec['retry_after_seconds'])) {
        $error = $error->withRetryAfter(frozen_now()->modify('+' . (int) $spec['retry_after_seconds'] . ' seconds'));
    }

    return $error;
}

final class ConformanceNotification extends Notification
{
    public function __construct(private readonly array $spec, private readonly array $clients) {}

    public function toFcm($notifiable): FcmMessage
    {
        return build_message($this->spec, $this->clients);
    }
}

final class TokenNotifiable
{
    use Notifiable;

    public function __construct(public readonly mixed $route) {}

    public function routeNotificationForFcm($notification = null)
    {
        return $this->route;
    }
}

final class RoutelessNotifiable
{
    use Notifiable;
}

/** A model with a route method for the topic channel, which PHP reads only on an anonymous notifiable. */
final class TopicRoutedNotifiable
{
    use Notifiable;

    public function routeNotificationForFcmTopic($notification = null)
    {
        return 'ignored-topic';
    }
}

/** A dispatcher that records every `NotificationFailed` it is given. */
function recorder(array &$events): Dispatcher
{
    $dispatcher = new Dispatcher();
    $dispatcher->listen(NotificationFailed::class, function (NotificationFailed $event) use (&$events): void {
        $events[] = event_summary($event);
    });

    return $dispatcher;
}

function doubles(array $case): array
{
    $clients = [];
    foreach ($case['clients'] ?? ['default' => []] as $name => $script) {
        $clients[$name] = new RecordingMessaging($script);
    }

    return $clients;
}

function calls(array $clients): array
{
    $calls = [];
    foreach ($clients as $name => $client) {
        $calls[$name] = $client->calls;
    }

    return $calls;
}

// ----------------------------------------------------------------------------------------------------------------
// The real pipeline: kreait/firebase-php against a Guzzle mock handler

/** The reply a scripted HTTP step gives. */
function reply(RequestInterface $request, array $step): ResponseInterface|Throwable
{
    if (isset($step['network_error'])) {
        return new ConnectException($step['network_error'], $request);
    }
    if (isset($step['request_error'])) {
        return new RequestException($step['request_error'], $request);
    }

    return new GuzzleHttp\Psr7\Response($step['status'], $step['headers'] ?? [], $step['body'] ?? '');
}

/** The access token endpoint's reply. */
function token_step(): array
{
    return [
        'status' => 200,
        'headers' => ['Content-Type' => 'application/json; charset=UTF-8'],
        'body' => encode([
            'access_token' => ACCESS_TOKEN,
            'scope' => FCM_SCOPE,
            'token_type' => 'Bearer',
            'expires_in' => 3600,
        ]),
    ];
}

/** The messaging client of the pinned SDK, with every HTTP request answered from `$steps`. */
function pipeline(array $steps, array &$requests): MessagingContract
{
    $capture = function (RequestInterface $request) use (&$requests, $steps): ResponseInterface|Throwable {
        $requests[] = describe($request);
        // The first request of a client is the one for its access token.
        // The last step is repeated when a case gives fewer replies than there are requests.
        $step = count($requests) === 1 ? token_step() : $steps[min(count($requests) - 2, count($steps) - 1)];

        return reply($request, $step);
    };
    $handler = new MockHandler(array_map(fn () => $capture, range(1, count($steps) + 1)));

    return (new Factory())
        ->withServiceAccount(service_account())
        ->withHttpClientOptions(HttpClientOptions::default()->withGuzzleHandler($handler))
        ->withClock(FrozenClock::at(frozen_now()))
        ->createMessaging();
}

// ----------------------------------------------------------------------------------------------------------------
// The groups

function run_message_case(array $case): array
{
    try {
        $message = build_message($case);

        return [
            'to_array' => encode($message->toArray()),
            'json_encode' => encode($message),
        ];
    } catch (Throwable $error) {
        return ['throws' => thrown($error)];
    }
}

function run_notification_case(array $case): array
{
    try {
        $notification = new FcmNotification(...($case['create'] ?? []));
        foreach ($case['calls'] ?? [] as $call) {
            $method = array_shift($call);
            $notification = $notification->{$method}(...$call);
        }
    } catch (Throwable $error) {
        return ['throws' => thrown($error)];
    }

    return ['to_array' => encode($notification->toArray())];
}

function run_channel_case(array $case): array
{
    $events = [];
    $clients = doubles($case);
    $notifiable = match ($case['notifiable'] ?? 'tokens') {
        'tokens' => new TokenNotifiable(resolve($case['route'] ?? null)),
        'routeless' => new RoutelessNotifiable(),
    };
    $out = [];
    try {
        $channel = new FcmChannel(recorder($events), $clients['default']);
        $result = $channel->send($notifiable, new ConformanceNotification($case['message'] ?? [], $clients));
        $out['returns'] = $result === null ? null : Collection::class;
        $out['reports'] = $result === null ? 0 : array_map(report_summary(...), $result->all());
    } catch (Throwable $error) {
        $out['throws'] = thrown($error);
    }
    $out['calls'] = calls($clients);
    $out['events'] = $events;

    return $out;
}

function run_topic_channel_case(array $case): array
{
    $events = [];
    $clients = doubles($case);
    $notifiable = match ($case['notifiable'] ?? 'model') {
        'anonymous' => route_anonymous($case['route'] ?? null),
        'model' => new TokenNotifiable(null),
        'topic-routed' => new TopicRoutedNotifiable(),
    };
    $out = [];
    try {
        $channel = new FcmTopicChannel(recorder($events), $clients['default']);
        $out['returns'] = $channel->send($notifiable, new ConformanceNotification($case['message'] ?? [], $clients));
    } catch (Throwable $error) {
        $out['throws'] = thrown($error);
    }
    $out['calls'] = calls($clients);
    $out['events'] = $events;

    return $out;
}

function route_anonymous(mixed $topic): AnonymousNotifiable
{
    $notifiable = new AnonymousNotifiable();
    if ($topic !== null) {
        $notifiable->route('fcm-topic', $topic);
    }

    return $notifiable;
}

/** What goes on the wire for a message shape: the SDK's own request, with its processors applied. */
function run_wire_case(array $case): array
{
    $tokens = resolve($case['tokens'] ?? []);
    $sent = max(1, count($tokens));
    $requests = [];
    $messaging = pipeline(array_fill(0, $sent, ['status' => 200, 'body' => SENT]), $requests);
    $out = [];
    try {
        $message = build_message($case['message'] ?? []);
        $out['result'] = match ($case['op']) {
            'send' => $messaging->send($message),
            'validate' => $messaging->validate($message),
            'send_multicast' => report_summary($messaging->sendMulticast($message, $tokens)),
        };
    } catch (Throwable $error) {
        $out['throws'] = error_summary($error);
    }
    $out['requests'] = fcm_requests($requests);
    $out['token_requests'] = count($requests) - count($out['requests']);

    return $out;
}

/** One scripted reply at a time, and what each channel then returns, throws or dispatches. */
function run_error_case(array $case): array
{
    $tokens = resolve($case['tokens'] ?? []);
    $route = resolve($case['route'] ?? []);
    $replies = $case['replies'] ?? array_fill(0, max(1, count($tokens), is_array($route) ? count($route) : 1), $case['reply']);
    $requests = [];
    $messaging = pipeline($replies, $requests);
    $events = [];
    $out = [];
    try {
        $out['outcome'] = match ($case['op']) {
            'send' => ['result' => $messaging->send(build_message($case['message'] ?? []))],
            'send_multicast' => ['report' => report_summary($messaging->sendMulticast(build_message($case['message'] ?? []), $tokens))],
            'channel' => channel_outcome(new FcmChannel(recorder($events), $messaging), $case),
            'topic_channel' => channel_outcome(new FcmTopicChannel(recorder($events), $messaging), $case),
        };
    } catch (Throwable $error) {
        $out['throws'] = error_summary($error);
    }
    $out['requests'] = count(fcm_requests($requests));
    $out['token_requests'] = count($requests) - $out['requests'];
    $out['events'] = $events;

    return $out;
}

/** A channel's `send()`, with a real client: its return value, or what it threw. */
function channel_outcome(FcmChannel|FcmTopicChannel $channel, array $case): array
{
    $clients = doubles($case);
    $notifiable = match ($case['op']) {
        'channel' => new TokenNotifiable(resolve($case['route'] ?? 'token')),
        'topic_channel' => route_anonymous($case['route'] ?? 'news'),
    };
    $result = $channel->send($notifiable, new ConformanceNotification($case['message'] ?? [], $clients));

    return ['returns' => is_object($result) ? get_class($result) : $result];
}

/** The request `google/auth` makes for an access token, and the assertion it signs. */
function run_token_case(array $case): array
{
    $requests = [];
    $capture = function (RequestInterface $request) use (&$requests, $case): ResponseInterface|Throwable {
        $requests[] = describe($request);

        return reply($request, $case['reply'] ?? token_step());
    };
    $http = HttpHandlerFactory::build(new Client(['handler' => new MockHandler([$capture])]));
    $scopes = ($case['scopes'] ?? 'port') === 'port' ? [FCM_SCOPE] : Factory::API_CLIENT_SCOPES;
    $out = [];
    try {
        $out['result'] = (new ServiceAccountCredentials($scopes, service_account()))->fetchAuthToken($http);
    } catch (Throwable $error) {
        $out['throws'] = thrown($error);
    }
    $request = $requests[0];
    parse_str($request['body'], $form);
    $out['request'] = ['method' => $request['method'], 'url' => $request['url'], 'headers' => $request['headers']] + $form;
    if (isset($form['assertion'])) {
        [$header, $claims, $signature] = explode('.', $form['assertion']);
        $out['assertion'] = [
            'header' => json_decode(jwt_part($header), true),
            'claims' => json_decode(jwt_part($claims), true),
            'signature' => bin2hex(jwt_part($signature)),
        ];
    }
    if (is_array($out['result'] ?? null) && isset($out['result']['issued_at'])) {
        $out['result']['issued_at'] -= Google\Auth\FROZEN_TIME;
    }

    return $out;
}

function jwt_part(string $part): string
{
    return base64_decode(strtr($part, '-_', '+/') . str_repeat('=', (4 - strlen($part) % 4) % 4));
}

/** Every public member the package declares. */
function inventory(): array
{
    $classes = [];
    foreach ([FcmMessage::class, FcmChannel::class, FcmTopicChannel::class, FcmNotification::class, FcmResource::class, Macroable::class] as $class) {
        $reflection = new ReflectionClass($class);
        $own = fn (ReflectionMethod|ReflectionProperty|ReflectionClassConstant $member): bool => $member->getDeclaringClass()->getName() === $class;
        $parent = $reflection->getParentClass();
        $constants = [];
        foreach (array_filter($reflection->getReflectionConstants(ReflectionClassConstant::IS_PUBLIC), $own) as $constant) {
            $constants[$constant->getName()] = $constant->getValue();
        }
        $classes[$class] = [
            'kind' => $reflection->isTrait() ? 'trait' : ($reflection->isAbstract() ? 'abstract class' : 'class'),
            'parent' => $parent === false ? null : $parent->getName(),
            'interfaces' => $reflection->getInterfaceNames(),
            'traits' => array_values($reflection->getTraitNames()),
            'constants' => $constants,
            'properties' => array_map(fn (ReflectionProperty $property) => [
                'name' => $property->getName(),
                'type' => (string) $property->getType(),
                'default' => encode($property->getDefaultValue()),
            ], array_filter($reflection->getProperties(ReflectionProperty::IS_PUBLIC), $own)),
            'methods' => array_map(fn (ReflectionMethod $method) => [
                'name' => $method->getName(),
                'static' => $method->isStatic(),
                'parameters' => array_map(fn (ReflectionParameter $parameter) => [
                    'name' => $parameter->getName(),
                    'type' => (string) $parameter->getType(),
                    'default' => $parameter->isDefaultValueAvailable() ? encode($parameter->getDefaultValue()) : null,
                ], $method->getParameters()),
                'returns' => (string) $method->getReturnType(),
            ], array_filter($reflection->getMethods(ReflectionMethod::IS_PUBLIC), $own)),
        ];
    }
    ksort($classes);

    return $classes;
}

$root = dirname(__DIR__);
$casesDir = "{$root}/cases";
$outDir = "{$root}/fixtures";
@mkdir($outDir, 0o755, true);

$installed = json_decode((string) file_get_contents(__DIR__ . '/vendor/composer/installed.json'), true);
$versions = [];
foreach ($installed['packages'] ?? $installed as $package) {
    $versions[$package['name']] = $package['version'];
}
ksort($versions);
$provenance = [
    'generator' => 'conformance/php/generate.php',
    'php' => PHP_VERSION,
    'packages' => $versions,
];

$groups = [
    'message' => run_message_case(...),
    'notification' => run_notification_case(...),
    'channel' => run_channel_case(...),
    'topic-channel' => run_topic_channel_case(...),
    'wire' => run_wire_case(...),
    'errors' => run_error_case(...),
    'token' => run_token_case(...),
];
$counts = [];
foreach ($groups as $group => $run) {
    $file = "{$casesDir}/{$group}.json";
    $cases = json_decode((string) file_get_contents($file), true, 512, JSON_THROW_ON_ERROR);
    $records = [];
    foreach ($cases['cases'] as $case) {
        $records[] = ['id' => $case['id'], 'in' => without_id($case), 'out' => $run($case)];
    }
    write("{$outDir}/{$group}.json", $provenance + ['group' => $group, 'cases' => $records]);
    $counts["{$group}.json"] = count($records);
}

write("{$outDir}/inventory.json", $provenance + ['classes' => inventory()]);
write("{$outDir}/manifest.json", $provenance + [
    'upstream' => ['package' => 'laravel-notification-channels/fcm', 'version' => '6.2.0'],
    'format_version' => 1,
    'cases' => array_sum($counts),
    'groups' => $counts,
]);
echo 'wrote ', array_sum($counts), " cases\n";
